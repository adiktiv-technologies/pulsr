use crate::{
    aligned::Aligned, AllocError, BatchMeta, PulseError, Sink, SliceFamily, TrackedSlice,
    TrackedSliceFamily, WindowedFamily, WindowedSlice,
};

/// Last accepted frame, owned locally and available until the next write or clear.
pub struct LatestStateSink<T: Copy> {
    data: Aligned<T>,
    meta: Option<BatchMeta>,
    updates: u64,
}
impl<T: Copy> LatestStateSink<T> {
    /// Reserves one aligned state of arbitrary positive dimension.
    ///
    /// # Errors
    /// `InvalidCapacity` for zero dimension, zero-sized elements or layout overflow. `VmMappingFailed` on null allocation.
    pub fn allocate(dim: usize) -> Result<Self, AllocError> {
        Ok(Self {
            data: Aligned::new(dim)?,
            meta: None,
            updates: 0,
        })
    }
    fn store(&mut self, meta: BatchMeta, values: &[T]) -> Result<(), PulseError> {
        if values.len() != self.dim() {
            return Err(PulseError::DspLengthMismatch);
        }
        self.data.write(values);
        self.meta = Some(meta);
        self.updates = self.updates.saturating_add(1);
        Ok(())
    }
    #[inline(always)]
    /// Borrows the most recent valid state in O(1), or None before publication or after clear.
    pub fn latest(&self) -> Option<TrackedSlice<'_, T>> {
        self.meta.map(|meta| TrackedSlice {
            meta,
            values: self.data.values(),
        })
    }
    #[inline(always)]
    /// Borrows the latest values without consuming them.
    pub fn latest_values(&self) -> Option<&[T]> {
        self.latest().map(|x| x.values)
    }
    /// Exact number of elements required on each send.
    pub const fn dim(&self) -> usize {
        self.data.len()
    }
    /// Successful publications since creation, saturating at u64::MAX.
    pub const fn updates(&self) -> u64 {
        self.updates
    }
    /// Whether a frame is currently available.
    pub const fn has_value(&self) -> bool {
        self.meta.is_some()
    }
    /// Forget the current value while retaining storage and update count.
    pub fn clear(&mut self) {
        self.meta = None
    }
    /// Diagnostic address of the storage. Read only through latest.
    pub fn as_ptr(&self) -> *const T {
        self.data.as_ptr()
    }
}
impl<T: Copy + 'static> Sink<SliceFamily<T>> for LatestStateSink<T> {
    fn send(&mut self, item: &[T]) -> Result<(), PulseError> {
        self.store(BatchMeta::single(self.updates, 0, 0), item)
    }
}
impl<T: Copy + 'static> Sink<TrackedSliceFamily<T>> for LatestStateSink<T> {
    fn send<'a>(&mut self, item: TrackedSlice<'a, T>) -> Result<(), PulseError> {
        self.store(item.meta, item.values)
    }
}
impl<T: Copy + 'static> Sink<WindowedFamily<T>> for LatestStateSink<T> {
    fn send<'a>(&mut self, item: WindowedSlice<'a, T>) -> Result<(), PulseError> {
        self.store(item.meta, item.values)
    }
}
