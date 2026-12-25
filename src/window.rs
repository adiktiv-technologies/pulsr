use crate::{
    buffer::WindowStorage, power, AllocError, BatchMeta, FrameFamily, PulseError, SliceFamily,
    Stage, TrackedSlice, TrackedSliceFamily, WindowedFamily, WindowedSlice,
};
#[cfg(feature = "timeseries")]
use crate::{SoaFamily, SoaSlice};

/// Sample type inferred by Builder::window from the preceding stage.
pub trait WindowInput: FrameFamily {
    /// Element type of the incoming values.
    type Sample: Copy + 'static;
}
impl<T: Copy + 'static> WindowInput for SliceFamily<T> {
    type Sample = T;
}
impl<T: Copy + 'static> WindowInput for TrackedSliceFamily<T> {
    type Sample = T;
}
#[cfg(feature = "timeseries")]
impl<T: Copy + 'static> WindowInput for SoaFamily<T> {
    type Sample = T;
}

/// Sliding windows with a contiguous, reusable output buffer.
pub struct WindowStage<T: Copy> {
    size: usize,
    hop: usize,
    batch_size: usize,
    storage: Option<WindowStorage<T>>,
}
impl<T: Copy> WindowStage<T> {
    /// Configures a window of size N and step H. Allocate before processing.
    pub fn new(size: usize, hop: usize) -> Self {
        Self {
            size,
            hop,
            batch_size: 0,
            storage: None,
        }
    }
    /// Window length N in samples.
    pub const fn size(&self) -> usize {
        self.size
    }
    /// Step H in samples.
    pub const fn hop(&self) -> usize {
        self.hop
    }
    /// Number of initialized samples retained for the next window.
    pub const fn buffered(&self) -> usize {
        match &self.storage {
            Some(s) => s.len(),
            None => 0,
        }
    }
    /// Discards the retained prefix without freeing storage.
    pub fn reset(&mut self) {
        if let Some(s) = &mut self.storage {
            s.reset()
        }
    }
    /// Reserves N samples and N/min(B,H) metadata slots.
    ///
    /// # Errors
    /// `NotPowerOfTwo` for invalid B, N or H, `InvalidWindow` for H > N, or a storage error for ZST, overflow or null allocation.
    pub fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        power("batch_size", batch_size)?;
        power("window_size", self.size)?;
        power("window_hop", self.hop)?;
        if self.hop > self.size {
            return Err(AllocError::InvalidWindow {
                size: self.size,
                hop: self.hop,
            });
        }
        self.storage = Some(WindowStorage::new(batch_size.min(self.hop), self.size)?);
        self.batch_size = batch_size;
        Ok(())
    }

    fn feed(
        &mut self,
        values: &[T],
        meta: BatchMeta,
        times: Option<&[u64]>,
        next: &mut impl FnMut(WindowedSlice<'_, T>) -> Result<(), PulseError>,
    ) -> Result<(), PulseError> {
        let storage = self.storage.as_mut().ok_or(PulseError::DspLengthMismatch)?;
        let batch = self.batch_size;
        if values.is_empty() || values.len() % batch != 0 {
            return Err(PulseError::InvalidBatchLength {
                expected: batch,
                actual: values.len(),
            });
        }
        if let Some(ts) = times {
            if ts.len() != values.len() {
                return Err(PulseError::InvalidBatchLength {
                    expected: values.len(),
                    actual: ts.len(),
                });
            }
        }
        // Comparing differences avoids overflow even for 0..=u64::MAX.
        let exact =
            meta.id_end.checked_sub(meta.id_start) == Some((values.len() / batch - 1) as u64);
        let grain = batch.min(self.hop);
        for (i, block) in values.chunks_exact(grain).enumerate() {
            let start = i * grain;
            let mut part = meta;
            if exact {
                part.id_start = meta.id_start + (start / batch) as u64;
                part.id_end = part.id_start;
            }
            if let Some(ts) = times {
                part.t_start = ts[start];
                part.t_end = ts[start + grain - 1];
            }
            storage.append(block, part);
            if storage.len() == self.size {
                let frame = storage.front().ok_or(PulseError::DspLengthMismatch)?;
                let result = next(WindowedSlice {
                    values: frame.values,
                    meta: frame.meta,
                });
                // Even a failed delivery consumes this window. Do not process the suffix.
                storage.slide(self.hop);
                result?;
            }
        }
        Ok(())
    }
}

impl<T: Copy + 'static> Stage<SliceFamily<T>> for WindowStage<T> {
    type Out = SliceFamily<T>;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        Self::allocate(self, batch_size)
    }
    fn process<'a, F>(&mut self, input: &'a [T], next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(&'b [T]) -> Result<(), PulseError>,
    {
        self.feed(input, BatchMeta::single(0, 0, 0), None, &mut |frame| {
            next(frame.values)
        })
    }
}

impl<T: Copy + 'static> Stage<TrackedSliceFamily<T>> for WindowStage<T> {
    type Out = WindowedFamily<T>;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        Self::allocate(self, batch_size)
    }
    fn process<'a, F>(&mut self, input: TrackedSlice<'a, T>, next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(WindowedSlice<'b, T>) -> Result<(), PulseError>,
    {
        self.feed(input.values, input.meta, None, next)
    }
}

#[cfg(feature = "timeseries")]
impl<T: Copy + 'static> Stage<SoaFamily<T>> for WindowStage<T> {
    type Out = WindowedFamily<T>;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        Self::allocate(self, batch_size)
    }
    fn process<'a, F>(&mut self, input: SoaSlice<'a, T>, next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(WindowedSlice<'b, T>) -> Result<(), PulseError>,
    {
        self.feed(input.values, input.meta, Some(input.timestamps), next)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Processing selection sampled once per input frame.
pub enum StageMode {
    /// Process normally.
    Active,
    /// Skip processing. Bypassable forwards the frame while RealFftStage suppresses output.
    Bypass,
}

/// Bypass forwards the complete input frame and freezes the inner state.
pub struct Bypassable<S> {
    inner: S,
    mode: StageMode,
}
impl<S> Bypassable<S> {
    /// Wraps a shape-preserving stage in active mode.
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            mode: StageMode::Active,
        }
    }
    /// Mode used on the next call.
    pub const fn mode(&self) -> StageMode {
        self.mode
    }
    /// Selects the next frame's mode without resetting retained state.
    pub fn set_mode(&mut self, mode: StageMode) {
        self.mode = mode
    }
    /// Borrows the wrapped stage.
    pub fn inner(&self) -> &S {
        &self.inner
    }
    /// Borrows the stage mutably for configuration or reset.
    pub fn inner_mut(&mut self) -> &mut S {
        &mut self.inner
    }
}
impl<I: FrameFamily, S: Stage<I, Out = I>> Stage<I> for Bypassable<S> {
    type Out = I;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        self.inner.allocate(batch_size)
    }
    fn process<'a, F>(&mut self, input: I::Frame<'a>, next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(I::Frame<'b>) -> Result<(), PulseError>,
    {
        match self.mode {
            StageMode::Active => self.inner.process(input, next),
            StageMode::Bypass => next(input),
        }
    }
}
