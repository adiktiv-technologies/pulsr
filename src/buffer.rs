use crate::{
    geometry, AllocError, BatchMeta, PulseError, Sink, SliceFamily, TrackedSlice,
    TrackedSliceFamily,
};
use alloc::alloc::{alloc, dealloc, Layout};
use core::{marker::PhantomData, mem::size_of, ptr::NonNull, slice};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackpressurePolicy {
    RejectNewest,
    SkipOldest,
}

/// One allocation: C elements followed by C/B metadata records.
/// Only the circular interval [head, head + len) is initialized for reading.
pub struct LocalBipBuffer<T: Copy> {
    base: NonNull<u8>,
    layout: Layout,
    meta_offset: usize,
    _owns: PhantomData<T>,
    batch_size: usize,
    capacity: usize,
    policy: BackpressurePolicy,
    head: usize,
    len: usize,
    skipped: usize,
    last: Option<BatchMeta>,
}

impl<T: Copy> LocalBipBuffer<T> {
    pub fn allocate(
        batch_size: usize,
        capacity: usize,
        policy: BackpressurePolicy,
    ) -> Result<Self, AllocError> {
        geometry(batch_size, capacity)?;
        let invalid = AllocError::InvalidCapacity {
            requested: capacity,
            min_required: batch_size,
        };
        if size_of::<T>() == 0 {
            return Err(invalid);
        }
        let mut data = Layout::array::<T>(capacity).map_err(|_| invalid)?;
        if cfg!(feature = "simd") {
            data = data.align_to(64).map_err(|_| invalid)?;
        }
        let records = Layout::array::<BatchMeta>(capacity / batch_size).map_err(|_| invalid)?;
        let (layout, meta_offset) = data.extend(records).map_err(|_| invalid)?;
        // SAFETY: checked nonzero layout, owned exclusively until Drop.
        let base = NonNull::new(unsafe { alloc(layout) }).ok_or(AllocError::VmMappingFailed)?;
        Ok(Self {
            base,
            layout,
            meta_offset,
            _owns: PhantomData,
            batch_size,
            capacity,
            policy,
            head: 0,
            len: 0,
            skipped: 0,
            last: None,
        })
    }
    pub const fn batch_size(&self) -> usize {
        self.batch_size
    }
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
    pub const fn len(&self) -> usize {
        self.len
    }
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Saturates at usize::MAX.
    pub const fn skipped_batches(&self) -> usize {
        self.skipped
    }
    pub fn as_ptr(&self) -> *const T {
        self.base.as_ptr().cast()
    }
    fn records(&self) -> *mut BatchMeta {
        // SAFETY: extend placed an aligned array of C/B records at this offset.
        unsafe { self.base.as_ptr().add(self.meta_offset).cast() }
    }
    pub fn push_batch(
        &mut self,
        values: &[T],
        t_start: u64,
        t_end: u64,
    ) -> Result<BatchMeta, PulseError> {
        if values.len() != self.batch_size {
            return Err(PulseError::InvalidBatchLength {
                expected: self.batch_size,
                actual: values.len(),
            });
        }
        if self.len == self.capacity && self.policy == BackpressurePolicy::RejectNewest {
            return Err(PulseError::Full);
        }
        let id = match self.last {
            None => 0,
            Some(m) => m.id_end.checked_add(1).ok_or(PulseError::Full)?,
        };
        let meta = BatchMeta::single(id, t_start, t_end);
        if self.len == self.capacity {
            self.advance(self.batch_size);
            self.skipped = self.skipped.saturating_add(1);
        }
        let tail = (self.head + self.len) & (self.capacity - 1);
        // SAFETY: tail is a B-multiple <= C-B. Exclusive access rules out
        // aliasing with values. Its unique metadata slot is below C/B.
        unsafe {
            self.base
                .as_ptr()
                .cast::<T>()
                .add(tail)
                .copy_from_nonoverlapping(values.as_ptr(), self.batch_size);
            self.records().add(tail / self.batch_size).write(meta);
        }
        self.len += self.batch_size;
        self.last = Some(meta);
        Ok(meta)
    }
    fn advance(&mut self, n: usize) {
        self.head = (self.head + n) & (self.capacity - 1);
        self.len -= n;
    }
    /// Borrow both initialized regions in FIFO order.
    pub fn regions(&self) -> (&[T], &[T]) {
        let a = self.len.min(self.capacity - self.head);
        // SAFETY: both disjoint ranges contain only complete initialized batches.
        // Layout bounds their sizes and the borrow prevents mutation.
        unsafe {
            (
                slice::from_raw_parts(self.as_ptr().add(self.head), a),
                slice::from_raw_parts(self.as_ptr(), self.len - a),
            )
        }
    }
    pub fn front(&self) -> Option<TrackedSlice<'_, T>> {
        let values = self.regions().0;
        if values.is_empty() {
            return None;
        }
        let start = self.head / self.batch_size;
        let end = start + values.len() / self.batch_size - 1;
        // SAFETY: both indices correspond to initialized slots of region A.
        let meta = unsafe { (*self.records().add(start)).merge(*self.records().add(end)) };
        Some(TrackedSlice { meta, values })
    }
    /// Consume whole batches only. On error the buffer is unchanged.
    pub fn consume(&mut self, count: usize) -> Result<(), PulseError> {
        if count > self.len || count % self.batch_size != 0 {
            return Err(PulseError::InvalidBatchLength {
                expected: self.batch_size,
                actual: count,
            });
        }
        self.advance(count);
        Ok(())
    }
    /// Returns elements delivered. A failed region remains queued.
    pub fn drain_into<Sk: Sink<SliceFamily<T>>>(
        &mut self,
        sink: &mut Sk,
    ) -> Result<usize, PulseError>
    where
        T: 'static,
    {
        self.drain(|frame| sink.send(frame.values))
    }
    /// Returns elements delivered, committing each successful region separately.
    pub fn drain_tracked_into<Sk: Sink<TrackedSliceFamily<T>>>(
        &mut self,
        sink: &mut Sk,
    ) -> Result<usize, PulseError>
    where
        T: 'static,
    {
        self.drain(|frame| sink.send(frame))
    }
    fn drain(
        &mut self,
        mut send: impl FnMut(TrackedSlice<'_, T>) -> Result<(), PulseError>,
    ) -> Result<usize, PulseError> {
        let total = self.len;
        while let Some(frame) = self.front() {
            let n = frame.values.len();
            send(frame)?;
            self.advance(n);
        }
        Ok(total)
    }
}
impl<T: Copy> Drop for LocalBipBuffer<T> {
    fn drop(&mut self) {
        // SAFETY: unique original allocation with identical layout. Copy values
        // and metadata need no drop, including overwritten and uninitialized slots.
        unsafe { dealloc(self.base.as_ptr(), self.layout) }
    }
}
