use crate::{
    aligned::Aligned, power, simd, AllocError, Complex, PulseError, SliceFamily, SpectrumFamily,
    Stage, StageMode, TrackedSlice, TrackedSliceFamily, WindowedFamily, WindowedSlice,
    WindowedSpectrum,
};
use alloc::{sync::Arc, vec::Vec};
use dasp_window::{Hanning, Window};
use realfft::{RealFftPlanner, RealToComplex};

/// Periodic FFT windows evaluated at phase i/N.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// *Available on crate feature `fft` only.* Coefficients are computed once during allocation.
pub enum WindowFn {
    /// Unit gain at every sample.
    Rectangular,
    /// Periodic Hann with coherent gain 0.5.
    Hann,
    /// Periodic Hamming with coherent gain 0.54.
    Hamming,
}
impl WindowFn {
    fn weight(self, i: usize, n: usize) -> f32 {
        let phase = i as f64 / n as f64;
        match self {
            Self::Rectangular => 1.,
            Self::Hann => Hanning::window(phase) as f32,
            Self::Hamming => (0.08 + 0.92 * Hanning::window(phase)) as f32,
        }
    }
}

pub(crate) fn validate_size(n: usize) -> Result<(), AllocError> {
    power("fft_size", n)?;
    if n < 2 {
        return Err(AllocError::InvalidCapacity {
            requested: n,
            min_required: 2,
        });
    }
    Ok(())
}

struct Plan {
    fft: Arc<dyn RealToComplex<f32>>,
    weights: Aligned<f32>,
    work: Aligned<f32>,
    scratch: Vec<Complex<f32>>,
    spectrum: Vec<Complex<f32>>,
}

/// Unnormalized real-to-complex transform. Bypass suppresses emission.
/// *Available on crate feature `fft` only.* Consumes exactly N real samples per active call.
pub struct RealFftStage {
    size: usize,
    window: WindowFn,
    mode: StageMode,
    plan: Option<Plan>,
}
impl RealFftStage {
    /// Configures a transform of N real samples. Allocate before use.
    pub fn new(fft_size: usize, window_fn: WindowFn) -> Self {
        Self {
            size: fft_size,
            window: window_fn,
            mode: StageMode::Active,
            plan: None,
        }
    }
    /// Real input length N.
    pub const fn fft_size(&self) -> usize {
        self.size
    }
    /// Number of complex bins including DC and Nyquist.
    pub const fn spectrum_len(&self) -> usize {
        self.size / 2 + 1
    }
    /// Selected periodic weighting function.
    pub const fn window_fn(&self) -> WindowFn {
        self.window
    }
    /// Mode sampled at the next window boundary.
    pub const fn mode(&self) -> StageMode {
        self.mode
    }
    /// Selects active processing or silent bypass.
    pub fn set_mode(&mut self, mode: StageMode) {
        self.mode = mode
    }
    /// Diagnostic coefficient address, null before allocation.
    pub fn weights_ptr(&self) -> *const f32 {
        self.plan
            .as_ref()
            .map_or(core::ptr::null(), |p| p.weights.as_ptr())
    }
    /// Diagnostic destructive input address, null before allocation.
    pub fn work_ptr(&self) -> *const f32 {
        self.plan
            .as_ref()
            .map_or(core::ptr::null(), |p| p.work.as_ptr())
    }
    /// Diagnostic plan scratch pointer. Scratch may be empty.
    pub fn scratch_ptr(&self) -> *const Complex<f32> {
        self.plan
            .as_ref()
            .map_or(core::ptr::null(), |p| p.scratch.as_ptr())
    }
    /// Diagnostic spectrum address, null before allocation.
    pub fn spectrum_ptr(&self) -> *const Complex<f32> {
        self.plan
            .as_ref()
            .map_or(core::ptr::null(), |p| p.spectrum.as_ptr())
    }

    /// Builds a plan and reserves all workspaces using the configured FFT size.
    ///
    /// # Errors
    /// `NotPowerOfTwo` for invalid N, `InvalidCapacity` for N < 2 or layout overflow, `VmMappingFailed` on null aligned allocation.
    pub fn allocate(&mut self, _batch_size: usize) -> Result<(), AllocError> {
        validate_size(self.size)?;
        let weights = Aligned::from_fn(self.size, |i| self.window.weight(i, self.size))?;
        let work = Aligned::from_fn(self.size, |_| 0.)?;
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(self.size);
        self.plan = Some(Plan {
            scratch: fft.make_scratch_vec(),
            spectrum: fft.make_output_vec(),
            fft,
            weights,
            work,
        });
        Ok(())
    }
    fn transform(&mut self, values: &[f32]) -> Result<Option<&[Complex<f32>]>, PulseError> {
        if self.mode == StageMode::Bypass {
            return Ok(None);
        }
        if values.len() != self.size {
            return Err(PulseError::DspLengthMismatch);
        }
        let p = self.plan.as_mut().ok_or(PulseError::DspLengthMismatch)?;
        let work = p.work.values_mut();
        simd::apply_window_f32(values, p.weights.values(), work);
        p.fft
            .process_with_scratch(work, &mut p.spectrum, &mut p.scratch)
            .map_err(|_| PulseError::DspLengthMismatch)?;
        Ok(Some(&p.spectrum))
    }
}

impl Stage<SliceFamily<f32>> for RealFftStage {
    type Out = SliceFamily<Complex<f32>>;
    fn allocate(&mut self, b: usize) -> Result<(), AllocError> {
        Self::allocate(self, b)
    }
    fn process<'a, F>(&mut self, input: &'a [f32], next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(&'b [Complex<f32>]) -> Result<(), PulseError>,
    {
        if let Some(bins) = self.transform(input)? {
            next(bins)?
        }
        Ok(())
    }
}

macro_rules! tracked_fft {
    ($family:ident,$frame:ident) => {
        impl Stage<$family<f32>> for RealFftStage {
            type Out = SpectrumFamily<f32>;
            fn allocate(&mut self, b: usize) -> Result<(), AllocError> {
                Self::allocate(self, b)
            }
            fn process<'a, F>(
                &mut self,
                input: $frame<'a, f32>,
                next: &mut F,
            ) -> Result<(), PulseError>
            where
                F: for<'b> FnMut(WindowedSpectrum<'b, f32>) -> Result<(), PulseError>,
            {
                if let Some(bins) = self.transform(input.values)? {
                    next(WindowedSpectrum {
                        meta: input.meta,
                        bins,
                    })?
                }
                Ok(())
            }
        }
    };
}
tracked_fft!(WindowedFamily, WindowedSlice);
tracked_fft!(TrackedSliceFamily, TrackedSlice);
