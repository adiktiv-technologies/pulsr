use crate::{
    geometry, AllocError, BatchMeta, PulseError, Sink, SliceFamily, TrackedSlice,
    TrackedSliceFamily,
};
use alloc::alloc::{alloc, dealloc, Layout};
use core::{marker::PhantomData, mem::size_of, ptr::NonNull, slice};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Action when the maximum unread length is reached.
pub enum BackpressurePolicy {
    /// Reject the incoming batch with `Full` and leave the queue unchanged.
    RejectNewest,
    /// Evict the oldest unread batch. A pinned SPSC collision still returns `Full`.
    SkipOldest,
}

#[cfg(feature = "timeseries")]
use crate::{SoaFamily, SoaSlice};

pub(crate) fn column<T>(count: usize) -> Result<Layout, core::alloc::LayoutError> {
    let layout = Layout::array::<T>(count)?;
    if cfg!(feature = "simd") {
        layout.align_to(64)
    } else {
        Ok(layout)
    }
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
    /// Preallocates storage for C samples in batches of B.
    ///
    /// # Errors
    /// Returns an error for invalid B or C, a zero-sized element, layout overflow, or a null allocation.
    pub fn allocate(
        batch_size: usize,
        capacity: usize,
        policy: BackpressurePolicy,
    ) -> Result<Self, AllocError> {
        Self::allocate_columns(batch_size, capacity, policy, false).map(|(buffer, _)| buffer)
    }

    pub(crate) fn allocate_columns(
        batch_size: usize,
        capacity: usize,
        policy: BackpressurePolicy,
        timed: bool,
    ) -> Result<(Self, usize), AllocError> {
        geometry(batch_size, capacity)?;
        let invalid = AllocError::InvalidCapacity {
            requested: capacity,
            min_required: batch_size,
        };
        if size_of::<T>() == 0 {
            return Err(invalid);
        }
        let data = column::<T>(capacity).map_err(|_| invalid)?;
        let (data, time_offset) = if timed {
            data.extend(column::<u64>(capacity).map_err(|_| invalid)?)
                .map_err(|_| invalid)?
        } else {
            (data, 0)
        };
        let records = Layout::array::<BatchMeta>(capacity / batch_size).map_err(|_| invalid)?;
        let (layout, meta_offset) = data.extend(records).map_err(|_| invalid)?;
        // SAFETY: checked nonzero layout, owned exclusively until Drop.
        let base = NonNull::new(unsafe { alloc(layout) }).ok_or(AllocError::VmMappingFailed)?;
        Ok((
            Self {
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
            },
            time_offset,
        ))
    }
    /// Elements per batch B.
    pub const fn batch_size(&self) -> usize {
        self.batch_size
    }
    /// Maximum queued samples C.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
    /// Number of unread samples.
    pub const fn len(&self) -> usize {
        self.len
    }
    /// Whether the queue has no unread samples.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Saturates at usize::MAX.
    /// Number of batches evicted by `SkipOldest`.
    pub const fn skipped_batches(&self) -> usize {
        self.skipped
    }
    /// Diagnostic base address. Read initialized elements through regions.
    pub fn as_ptr(&self) -> *const T {
        self.base.as_ptr().cast()
    }
    pub(crate) fn records(&self) -> *mut BatchMeta {
        // SAFETY: extend placed an aligned array of C/B records at this offset.
        unsafe { self.base.as_ptr().add(self.meta_offset).cast() }
    }
    /// Copies one batch, assigning the next stream identifier.
    ///
    /// # Errors
    /// `InvalidBatchLength` unless exactly B samples, `Full` on rejection or ID exhaustion.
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
        self.append(values, meta);
        self.last = Some(meta);
        Ok(meta)
    }

    fn tail(&self) -> usize {
        (self.head + self.len) & (self.capacity - 1)
    }

    fn append(&mut self, values: &[T], meta: BatchMeta) {
        assert_eq!(values.len(), self.batch_size);
        assert!(self.len < self.capacity);
        let tail = self.tail();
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
    }
    fn advance(&mut self, n: usize) {
        self.head = (self.head + n) & (self.capacity - 1);
        self.len -= n;
    }
    /// Borrows initialized regions in FIFO order, the second starting at index zero.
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
    /// Borrows the first contiguous region with its outer endpoints, or None when empty.
    pub fn front(&self) -> Option<TrackedSlice<'_, T>> {
        let values = self.regions().0;
        if values.is_empty() {
            return None;
        }
        let meta = self.region_meta(self.head, values.len());
        Some(TrackedSlice { meta, values })
    }

    fn region_meta(&self, offset: usize, len: usize) -> BatchMeta {
        let start = offset / self.batch_size;
        let end = start + len / self.batch_size - 1;
        // SAFETY: callers pass a nonempty initialized region from regions().
        unsafe { (*self.records().add(start)).merge(*self.records().add(end)) }
    }
    /// Consume whole batches only. On error the buffer is unchanged.
    /// Advances the read cursor by count samples.
    ///
    /// # Errors
    /// `InvalidBatchLength` if count exceeds len or is not divisible by B.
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
    /// Sends contiguous regions in order and returns the number of samples accepted.
    ///
    /// # Errors
    /// Propagates the sink error, retaining its region and all later data.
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
    /// Sends regions with their batch and time bounds.
    ///
    /// # Errors
    /// Propagates the sink error, retaining its region and all later data.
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

/// Linear use of the same aligned arena. The head always remains at zero.
pub(crate) struct WindowStorage<T: Copy>(LocalBipBuffer<T>);
impl<T: Copy> WindowStorage<T> {
    pub fn new(grain: usize, size: usize) -> Result<Self, AllocError> {
        LocalBipBuffer::allocate(grain, size, BackpressurePolicy::RejectNewest).map(Self)
    }
    pub fn reset(&mut self) {
        self.0.len = 0;
    }
    /// Number of unread samples.
    pub const fn len(&self) -> usize {
        self.0.len
    }
    pub fn append(&mut self, values: &[T], meta: BatchMeta) {
        self.0.append(values, meta)
    }
    /// Borrows the first contiguous region with its outer endpoints, or None when empty.
    pub fn front(&self) -> Option<TrackedSlice<'_, T>> {
        self.0.front()
    }
    pub fn slide(&mut self, hop: usize) {
        let b = &mut self.0;
        assert!(hop <= b.len && hop % b.batch_size == 0);
        let keep = b.len - hop;
        if keep != 0 {
            // SAFETY: head is always zero. Both source ranges are within the
            // initialized prefix, and copy permits overlapping destinations.
            unsafe {
                let values = b.base.as_ptr().cast::<T>();
                values.add(hop).copy_to(values, keep);
                let records = b.records();
                records
                    .add(hop / b.batch_size)
                    .copy_to(records, keep / b.batch_size);
            }
        }
        b.len = keep;
    }
}

#[cfg(feature = "timeseries")]
/// *Available on crate feature `timeseries` only.* One cursor advances equal-length columns together.
pub struct LocalSoaBipBuffer<T: Copy> {
    data: LocalBipBuffer<T>,
    time_offset: usize,
}

#[cfg(feature = "timeseries")]
impl<T: Copy> LocalSoaBipBuffer<T> {
    /// Preallocates storage for C samples in batches of B.
    ///
    /// # Errors
    /// Returns an error for invalid B or C, a zero-sized element, layout overflow, or a null allocation.
    pub fn allocate(
        batch_size: usize,
        capacity: usize,
        policy: BackpressurePolicy,
    ) -> Result<Self, AllocError> {
        let (data, time_offset) =
            LocalBipBuffer::allocate_columns(batch_size, capacity, policy, true)?;
        Ok(Self { data, time_offset })
    }
    /// Elements per batch B.
    pub const fn batch_size(&self) -> usize {
        self.data.batch_size()
    }
    /// Maximum queued samples C.
    pub const fn capacity(&self) -> usize {
        self.data.capacity()
    }
    /// Number of unread samples.
    pub const fn len(&self) -> usize {
        self.data.len()
    }
    /// Whether the queue has no unread samples.
    pub const fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    /// Number of batches evicted by `SkipOldest`.
    pub const fn skipped_batches(&self) -> usize {
        self.data.skipped_batches()
    }
    /// Diagnostic value base. Read initialized values through regions.
    pub fn values_ptr(&self) -> *const T {
        self.data.as_ptr()
    }
    /// Diagnostic timestamp base. Read initialized times through regions.
    pub fn timestamps_ptr(&self) -> *const u64 {
        // SAFETY: allocate_columns(true) placed C aligned timestamps at this offset.
        unsafe { self.data.base.as_ptr().add(self.time_offset).cast() }
    }
    /// Copies one pair of columns and derives inclusive time bounds.
    ///
    /// # Errors
    /// `InvalidBatchLength` unless both lengths equal B, `Full` on rejection or ID exhaustion.
    pub fn push_soa_batch(
        &mut self,
        timestamps: &[u64],
        values: &[T],
    ) -> Result<BatchMeta, PulseError> {
        let expected = self.batch_size();
        for actual in [values.len(), timestamps.len()] {
            if actual != expected {
                return Err(PulseError::InvalidBatchLength { expected, actual });
            }
        }
        // Dropping the oldest batch leaves the physical tail unchanged.
        let tail = self.data.tail();
        let meta = self
            .data
            .push_batch(values, timestamps[0], timestamps[expected - 1])?;
        // SAFETY: exclusive access, validated B timestamps, tail <= C-B. No
        // fallible operation or observation between the two column writes.
        unsafe {
            self.timestamps_ptr()
                .cast_mut()
                .add(tail)
                .copy_from_nonoverlapping(timestamps.as_ptr(), expected)
        }
        Ok(meta)
    }
    fn region<'a>(&'a self, offset: usize, values: &'a [T]) -> Option<SoaSlice<'a, T>> {
        if values.is_empty() {
            return None;
        }
        let meta = self.data.region_meta(offset, values.len());
        // SAFETY: each successful push initializes matching ranges in both
        // columns. The same cursor and lifetime bound both borrowed slices.
        let timestamps =
            unsafe { slice::from_raw_parts(self.timestamps_ptr().add(offset), values.len()) };
        Some(SoaSlice {
            values,
            timestamps,
            meta,
        })
    }
    /// Borrows the first contiguous region with its outer endpoints, or None when empty.
    pub fn front(&self) -> Option<SoaSlice<'_, T>> {
        self.region(self.data.head, self.data.regions().0)
    }
    /// Borrows initialized regions in FIFO order, the second starting at index zero.
    pub fn regions(&self) -> (Option<SoaSlice<'_, T>>, Option<SoaSlice<'_, T>>) {
        let (a, b) = self.data.regions();
        (self.region(self.data.head, a), self.region(0, b))
    }
    /// Advances the read cursor by count samples.
    ///
    /// # Errors
    /// `InvalidBatchLength` if count exceeds len or is not divisible by B.
    pub fn consume(&mut self, count: usize) -> Result<(), PulseError> {
        self.data.consume(count)
    }
    /// Sends contiguous regions in order and returns the number of samples accepted.
    ///
    /// # Errors
    /// Propagates the sink error, retaining its region and all later data.
    pub fn drain_into<Sk: Sink<SoaFamily<T>>>(&mut self, sink: &mut Sk) -> Result<usize, PulseError>
    where
        T: 'static,
    {
        let total = self.len();
        while let Some(frame) = self.front() {
            let count = frame.values.len();
            sink.send(frame)?;
            self.data.advance(count);
        }
        Ok(total)
    }
}
