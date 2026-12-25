//! One writer and one reader. Counters count batches, not samples.
use crate::{
    geometry, AllocError, BackpressurePolicy, BatchMeta, LocalBipBuffer, PulseError, Sink,
    SliceFamily, TrackedSlice, TrackedSliceFamily,
};
#[cfg(feature = "timeseries")]
use crate::{SoaFamily, SoaSlice};
use alloc::sync::Arc;
use core::{
    slice,
    sync::atomic::{
        AtomicBool, AtomicUsize,
        Ordering::{AcqRel, Acquire, Relaxed, Release},
    },
};

#[repr(align(64))]
struct Line<A>(A);
const FREE: usize = usize::MAX;

struct Shared<T: Copy> {
    // Only the allocation and its immutable geometry are used, never the local FIFO.
    arena: LocalBipBuffer<T>,
    time_offset: usize,
    k: usize,
    mask: usize,
    policy: BackpressurePolicy,
    head: Line<AtomicUsize>,
    tail: Line<AtomicUsize>,
    pin: Line<AtomicUsize>,
    skipped: Line<AtomicUsize>,
    producer_alive: Line<AtomicBool>,
    consumer_alive: Line<AtomicBool>,
}

// SAFETY: the allocation is owned until the last Arc drops. Only Copy+Send
// values can cross threads. Neither endpoint is cloneable.
unsafe impl<T: Copy + Send> Send for Shared<T> {}
// SAFETY: no safe method exposes arena contents through a shared endpoint.
// Only the exclusive writer initializes unpublished slots, and only the
// exclusive reader borrows claimed slots, protected by Pin until callback exit.
unsafe impl<T: Copy + Send> Sync for Shared<T> {}

struct Pin<'a>(&'a AtomicUsize);
impl Drop for Pin<'_> {
    fn drop(&mut self) {
        // All borrowed reads finish before a writer can reuse this physical range.
        self.0.store(FREE, Release);
    }
}

impl<T: Copy> Shared<T> {
    fn allocate(
        b: usize,
        c: usize,
        policy: BackpressurePolicy,
        timed: bool,
    ) -> Result<Arc<Self>, AllocError> {
        geometry(b, c)?;
        let invalid = AllocError::InvalidCapacity {
            requested: c,
            min_required: b,
        };
        let physical = c.checked_mul(2).ok_or(invalid)?;
        let (arena, time_offset) = LocalBipBuffer::allocate_columns(b, physical, policy, timed)
            .map_err(|err| match err {
                AllocError::InvalidCapacity { .. } => invalid,
                other => other,
            })?;
        Ok(Arc::new(Self {
            arena,
            time_offset,
            k: c / b,
            mask: physical / b - 1,
            policy,
            head: Line(AtomicUsize::new(0)),
            tail: Line(AtomicUsize::new(0)),
            pin: Line(AtomicUsize::new(FREE)),
            skipped: Line(AtomicUsize::new(0)),
            producer_alive: Line(AtomicBool::new(true)),
            consumer_alive: Line(AtomicBool::new(true)),
        }))
    }
    fn times(&self) -> *mut u64 {
        // SAFETY: time_offset is zero for scalar storage, otherwise the checked
        // aligned column offset. Only timed endpoints dereference this pointer.
        unsafe {
            self.arena
                .as_ptr()
                .cast::<u8>()
                .cast_mut()
                .add(self.time_offset)
                .cast()
        }
    }
    fn len(&self) -> usize {
        let h = self.head.0.load(Acquire);
        // Two independent observations can straddle a skip. Bound the estimate.
        self.tail.0.load(Acquire).wrapping_sub(h).min(self.k) * self.arena.batch_size()
    }
}

struct Writer<T: Copy> {
    shared: Arc<Shared<T>>,
    next: Option<u64>,
}
struct Reader<T: Copy> {
    shared: Arc<Shared<T>>,
}
impl<T: Copy> Drop for Writer<T> {
    fn drop(&mut self) {
        self.shared.producer_alive.0.store(false, Release)
    }
}
impl<T: Copy> Drop for Reader<T> {
    fn drop(&mut self) {
        self.shared.consumer_alive.0.store(false, Release)
    }
}

impl<T: Copy> Writer<T> {
    fn push(
        &mut self,
        values: &[T],
        times: Option<&[u64]>,
        start: u64,
        end: u64,
    ) -> Result<BatchMeta, PulseError> {
        let q = &self.shared;
        if !q.consumer_alive.0.load(Acquire) {
            return Err(PulseError::Disconnected);
        }
        let b = q.arena.batch_size();
        if values.len() != b {
            return Err(PulseError::InvalidBatchLength {
                expected: b,
                actual: values.len(),
            });
        }
        assert_eq!(times.is_some(), q.time_offset != 0);
        let id = self.next.ok_or(PulseError::Full)?;
        let meta = if let Some(ts) = times {
            if ts.len() != b {
                return Err(PulseError::InvalidBatchLength {
                    expected: b,
                    actual: ts.len(),
                });
            }
            BatchMeta::single(id, ts[0], ts[b - 1])
        } else {
            BatchMeta::single(id, start, end)
        };
        let t = q.tail.0.load(Relaxed);
        let h = q.head.0.load(Acquire);
        let full = t.wrapping_sub(h) == q.k;
        let slot = t & q.mask;
        // The first possible collision is the pinned base after 2K positions.
        // At least K unread batches then follow the detached snapshot (at most K).
        // Acquire on head observes pin publication before a successful claim.
        if full && (q.policy == BackpressurePolicy::RejectNewest || q.pin.0.load(Acquire) == slot) {
            return Err(PulseError::Full);
        }
        let offset = slot * b;
        // SAFETY: slot is outside the unread prefix (distance <= K < 2K).
        // A racing claim of that prefix cannot include slot. Older loans cannot
        // be crossed because the writer visits every slot and stops at their base.
        // The Release clearing pin synchronizes prior reads with reuse. All three
        // writes are bounded by the common layout and precede tail publication.
        unsafe {
            q.arena
                .as_ptr()
                .cast_mut()
                .add(offset)
                .copy_from_nonoverlapping(values.as_ptr(), b);
            if let Some(ts) = times {
                q.times()
                    .add(offset)
                    .copy_from_nonoverlapping(ts.as_ptr(), b);
            }
            q.arena.records().add(slot).write(meta);
        }
        if full
            && q.head
                .0
                .compare_exchange(h, h.wrapping_add(1), AcqRel, Acquire)
                .is_ok()
        {
            // Only this producer changes the loss counter.
            q.skipped
                .0
                .store(q.skipped.0.load(Relaxed).saturating_add(1), Release);
        }
        self.next = id.checked_add(1);
        q.tail.0.store(t.wrapping_add(1), Release);
        Ok(meta)
    }
}

impl<T: Copy> Reader<T> {
    fn drain(
        &mut self,
        mut send: impl FnMut(BatchMeta, &[T], &[u64]) -> Result<(), PulseError>,
    ) -> Result<usize, PulseError> {
        let q = &self.shared;
        let b = q.arena.batch_size();
        loop {
            let alive = q.producer_alive.0.load(Acquire);
            let h = q.head.0.load(Acquire);
            let base = h & q.mask;
            q.pin.0.store(base, Release);
            let _guard = Pin(&q.pin.0);
            // Validate the candidate *before* sampling tail. This RMW publishes pin
            // into the head modification order, even if h wrapped during preemption.
            // The first competing skip acquires it; subsequent pushes must see pin.
            // Thus head cannot make a full usize turn before the claim below.
            if q.head.0.compare_exchange(h, h, AcqRel, Acquire).is_err() {
                continue;
            }
            let t = q.tail.0.load(Acquire);
            let n = t.wrapping_sub(h);
            if n == 0 {
                return if alive {
                    Ok(0)
                } else {
                    Err(PulseError::Disconnected)
                };
            }
            if n > q.k || q.head.0.compare_exchange(h, t, AcqRel, Acquire).is_err() {
                continue;
            }
            let first = n.min(q.mask + 1 - base);
            for (slot, count) in [(base, first), (0, n - first)] {
                if count == 0 {
                    break;
                }
                let offset = slot * b;
                let len = count * b;
                // SAFETY: tail Acquire observes initialization of every slot. The CAS
                // detached exactly this snapshot. Its two pieces stay pinned across both
                // calls, including error and unwind paths. Admitted IDs are consecutive
                // because the producer only ever discards an unread prefix.
                let (meta, values, times) = unsafe {
                    let records = q.arena.records().add(slot);
                    let meta = (*records).merge(*records.add(count - 1));
                    let values = slice::from_raw_parts(q.arena.as_ptr().add(offset), len);
                    let times = if q.time_offset == 0 {
                        &[][..]
                    } else {
                        slice::from_raw_parts(q.times().add(offset), len)
                    };
                    (meta, values, times)
                };
                send(meta, values, times)?;
            }
            return Ok(n * b);
        }
    }
}

macro_rules! endpoint {
    ($name:ident,$half:ident,$alive:ident,$description:literal) => {
        #[doc=$description]
        pub struct $name<T: Copy>($half<T>);
        impl<T: Copy> $name<T> {
            /// Number of samples in one admission.
            pub fn batch_size(&self) -> usize {
                self.0.shared.arena.batch_size()
            }
            /// Maximum unread samples, excluding the detached snapshot.
            pub fn capacity(&self) -> usize {
                self.0.shared.arena.capacity() / 2
            }
            /// Concurrent estimate of unread samples, bounded by capacity.
            pub fn len(&self) -> usize {
                self.0.shared.len()
            }
            /// Whether the observed unread length is zero.
            pub fn is_empty(&self) -> bool {
                self.len() == 0
            }
            /// Number of evicted batches, saturating at usize::MAX.
            pub fn skipped_batches(&self) -> usize {
                self.0.shared.skipped.0.load(Acquire)
            }
            /// Whether the peer has dropped. Published batches remain readable.
            pub fn is_disconnected(&self) -> bool {
                !self.0.shared.$alive.0.load(Acquire)
            }
        }
    };
}
endpoint!(
    SpscProducer,
    Writer,
    consumer_alive,
    "Unique scalar writer. Requires pointer-width CAS. *Available on crate feature `spsc` only.*"
);
endpoint!(
    SpscConsumer,
    Reader,
    producer_alive,
    "Unique scalar reader. Requires pointer-width CAS. *Available on crate feature `spsc` only.*"
);
#[cfg(feature = "timeseries")]
endpoint!(
    SpscSoaProducer,
    Writer,
    consumer_alive,
    "Unique paired-column writer. *Available on crate features `spsc` and `timeseries` only.*"
);
#[cfg(feature = "timeseries")]
endpoint!(
    SpscSoaConsumer,
    Reader,
    producer_alive,
    "Unique paired-column reader. *Available on crate features `spsc` and `timeseries` only.*"
);

/// Creates a scalar FIFO with 2C physical samples. Requires pointer-width CAS. *Available on crate feature `spsc` only.*
///
/// # Errors
/// Returns a geometry error for invalid B or C, `InvalidCapacity` for zero-sized
/// elements or layout overflow, or `VmMappingFailed` for a null arena allocation.
pub fn spsc_channel<T: Copy>(
    batch_size: usize,
    capacity: usize,
    policy: BackpressurePolicy,
) -> Result<(SpscProducer<T>, SpscConsumer<T>), AllocError> {
    let shared = Shared::allocate(batch_size, capacity, policy, false)?;
    Ok((
        SpscProducer(Writer {
            shared: shared.clone(),
            next: Some(0),
        }),
        SpscConsumer(Reader { shared }),
    ))
}

/// Creates a paired FIFO with 2C samples per column. *Available on crate features `spsc` and `timeseries` only.*
///
/// # Errors
/// Returns a geometry error for invalid B or C, `InvalidCapacity` for zero-sized
/// elements or layout overflow, or `VmMappingFailed` for a null arena allocation.
#[cfg(feature = "timeseries")]
pub fn spsc_soa_channel<T: Copy>(
    batch_size: usize,
    capacity: usize,
    policy: BackpressurePolicy,
) -> Result<(SpscSoaProducer<T>, SpscSoaConsumer<T>), AllocError> {
    let shared = Shared::allocate(batch_size, capacity, policy, true)?;
    Ok((
        SpscSoaProducer(Writer {
            shared: shared.clone(),
            next: Some(0),
        }),
        SpscSoaConsumer(Reader { shared }),
    ))
}

impl<T: Copy> SpscProducer<T> {
    /// Copies one batch and publishes its inclusive time bounds.
    ///
    /// # Errors
    /// `Disconnected` after reader drop, `InvalidBatchLength` unless exactly B,
    /// `Full` on rejection, pinned collision or ID exhaustion.
    pub fn push_batch(
        &mut self,
        values: &[T],
        t_start: u64,
        t_end: u64,
    ) -> Result<BatchMeta, PulseError> {
        self.0.push(values, None, t_start, t_end)
    }
}
#[cfg(feature = "timeseries")]
impl<T: Copy> SpscSoaProducer<T> {
    /// Publishes both columns together after validating both lengths.
    ///
    /// # Errors
    /// `Disconnected` after reader drop, `InvalidBatchLength` unless both lengths
    /// equal B, `Full` on rejection, pinned collision or ID exhaustion.
    pub fn push_soa_batch(
        &mut self,
        timestamps: &[u64],
        values: &[T],
    ) -> Result<BatchMeta, PulseError> {
        self.0.push(values, Some(timestamps), 0, 0)
    }
}

impl<T: Copy> SpscConsumer<T> {
    /// Diagnostic base address of the 2C sample allocation. Read only via drain.
    pub fn values_ptr(&self) -> *const T {
        self.0.shared.arena.as_ptr()
    }
    /// Alias of values_ptr.
    pub fn as_ptr(&self) -> *const T {
        self.values_ptr()
    }
    /// Detaches one snapshot, lending at most two regions. Returns sample count.
    ///
    /// # Errors
    /// `Disconnected` when closed and empty. A sink error discards the remaining snapshot.
    pub fn drain_into<Sk: Sink<SliceFamily<T>>>(
        &mut self,
        sink: &mut Sk,
    ) -> Result<usize, PulseError>
    where
        T: 'static,
    {
        self.0.drain(|_, values, _| sink.send(values))
    }
    /// Detaches one snapshot with exact region endpoints. Returns sample count.
    ///
    /// # Errors
    /// `Disconnected` when closed and empty. A sink error discards the remaining snapshot.
    pub fn drain_tracked_into<Sk: Sink<TrackedSliceFamily<T>>>(
        &mut self,
        sink: &mut Sk,
    ) -> Result<usize, PulseError>
    where
        T: 'static,
    {
        self.0
            .drain(|meta, values, _| sink.send(TrackedSlice { meta, values }))
    }
}
#[cfg(feature = "timeseries")]
impl<T: Copy> SpscSoaConsumer<T> {
    /// Diagnostic value base. Read only via drain.
    pub fn values_ptr(&self) -> *const T {
        self.0.shared.arena.as_ptr()
    }
    /// Diagnostic timestamp base. Read only via drain.
    pub fn timestamps_ptr(&self) -> *const u64 {
        self.0.shared.times()
    }
    /// Detaches one snapshot, lending at most two paired regions. Returns sample count.
    ///
    /// # Errors
    /// `Disconnected` when closed and empty. A sink error discards the remaining snapshot.
    pub fn drain_into<Sk: Sink<SoaFamily<T>>>(&mut self, sink: &mut Sk) -> Result<usize, PulseError>
    where
        T: 'static,
    {
        self.0.drain(|meta, values, timestamps| {
            sink.send(SoaSlice {
                meta,
                values,
                timestamps,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FnSink;
    #[test]
    fn counter_wrap() {
        let (mut tx, mut rx) = spsc_channel(1, 4, BackpressurePolicy::SkipOldest).unwrap();
        let q = &tx.0.shared;
        q.head.0.store(usize::MAX - 2, Relaxed);
        q.tail.0.store(usize::MAX - 2, Relaxed);
        for i in 0..6 {
            tx.push_batch(&[i], i, i).unwrap();
        }
        assert_eq!(rx.len(), 4);
        assert_eq!(rx.skipped_batches(), 2);
        let mut next = 2;
        rx.drain_into(&mut FnSink(|s: &[u64]| {
            for &v in s {
                assert_eq!(v, next);
                next += 1;
            }
            Ok(())
        }))
        .unwrap();
        assert_eq!(next, 6);
    }
}
