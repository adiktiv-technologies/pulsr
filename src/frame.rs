use core::marker::PhantomData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Inclusive batch and time endpoints in stream order. Timestamp units are caller-defined.
pub struct BatchMeta {
    /// First contributing batch identifier.
    pub id_start: u64,
    /// Last contributing batch identifier.
    pub id_end: u64,
    /// Time of the first contributing sample or frame.
    pub t_start: u64,
    /// Time of the last contributing sample or frame.
    pub t_end: u64,
}
impl BatchMeta {
    #[inline(always)]
    /// Creates metadata for one batch without checking time order.
    pub const fn single(batch_id: u64, t_start: u64, t_end: u64) -> Self {
        Self {
            id_start: batch_id,
            id_end: batch_id,
            t_start,
            t_end,
        }
    }
    /// Keeps the outer endpoints in stream order, without checking adjacency.
    #[inline(always)]
    pub const fn merge(self, last: Self) -> Self {
        Self {
            id_end: last.id_end,
            t_end: last.t_end,
            ..self
        }
    }
}

/// A family of borrowed frames parameterized by the lifetime of each loan.
pub trait FrameFamily {
    /// The representation a stage may borrow for one callback.
    type Frame<'a>;
}
/// Borrowed slices without lineage.
pub struct SliceFamily<T>(PhantomData<T>);
impl<T: 'static> FrameFamily for SliceFamily<T> {
    type Frame<'a> = &'a [T];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// A contiguous slice with batch and time endpoints.
pub struct TrackedSlice<'a, T> {
    /// Lineage of the samples contributing to this frame.
    pub meta: BatchMeta,
    /// Samples borrowed for the duration of the call.
    pub values: &'a [T],
}
/// Family of tracked slices.
pub struct TrackedSliceFamily<T>(PhantomData<T>);
impl<T: 'static> FrameFamily for TrackedSliceFamily<T> {
    type Frame<'a> = TrackedSlice<'a, T>;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints() {
        let first = BatchMeta::single(0, 3, 5);
        let last = BatchMeta::single(1, 4, 8);
        assert_eq!(
            first.merge(first).merge(last),
            BatchMeta {
                id_start: 0,
                id_end: 1,
                t_start: 3,
                t_end: 8
            }
        );
    }
}

/// Contiguous window and the outer bounds of its contributing batches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowedSlice<'a, T> {
    /// Lineage of the samples contributing to this frame.
    pub meta: BatchMeta,
    /// Samples borrowed for the duration of the call.
    pub values: &'a [T],
}

/// Family of contiguous tracked windows.
pub struct WindowedFamily<T>(PhantomData<T>);
impl<T: 'static> FrameFamily for WindowedFamily<T> {
    type Frame<'a> = WindowedSlice<'a, T>;
}

#[cfg(feature = "timeseries")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Paired timestamp and value columns of equal length. *Available on crate feature `timeseries` only.*
pub struct SoaSlice<'a, T> {
    /// Lineage of the samples contributing to this frame.
    pub meta: BatchMeta,
    /// One timestamp per value, in acquisition order.
    pub timestamps: &'a [u64],
    /// Samples borrowed for the duration of the call.
    pub values: &'a [T],
}

#[cfg(feature = "timeseries")]
/// Family of paired timestamp and sample columns. *Available on crate feature `timeseries` only.*
pub struct SoaFamily<T>(PhantomData<T>);
#[cfg(feature = "timeseries")]
impl<T: 'static> FrameFamily for SoaFamily<T> {
    type Frame<'a> = SoaSlice<'a, T>;
}

#[cfg(feature = "fft")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// One-sided complex spectrum with window lineage. *Available on crate feature `fft` only.*
pub struct WindowedSpectrum<'a, T> {
    /// Lineage of the samples contributing to this frame.
    pub meta: BatchMeta,
    /// Bins in ascending order from DC to Nyquist.
    pub bins: &'a [crate::Complex<T>],
}

#[cfg(feature = "fft")]
/// Family of tracked one-sided spectra. *Available on crate feature `fft` only.*
pub struct SpectrumFamily<T>(PhantomData<T>);
#[cfg(feature = "fft")]
impl<T: 'static> FrameFamily for SpectrumFamily<T> {
    type Frame<'a> = WindowedSpectrum<'a, T>;
}
