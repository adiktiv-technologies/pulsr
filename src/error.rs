use core::fmt::{self, Display, Formatter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Configuration or storage failure before processing.
pub enum AllocError {
    /// A required dimension was zero or not a power of two.
    NotPowerOfTwo {
        /// Name of the invalid parameter.
        field: &'static str,
        /// Supplied dimension.
        value: usize,
    },
    /// The window hop exceeds its size.
    InvalidWindow {
        /// Window length in samples.
        size: usize,
        /// Distance between successive window starts.
        hop: usize,
    },
    /// Insufficient capacity, unsupported element size or layout overflow.
    InvalidCapacity {
        /// Provided capacity or available bin count.
        requested: usize,
        /// Minimum dimension required by this operation.
        min_required: usize,
    },
    /// Reserved for compatibility with 0.1. No page mapping in 0.2.
    BelowOsPageGranularity {
        /// Reserved requested size in bytes.
        bytes: usize,
        /// Reserved minimum page size in bytes.
        min_bytes: usize,
    },
    /// Reserved legacy mapping error, also returned for a null arena allocation.
    VmMappingFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Runtime admission, processing or delivery failure.
pub enum PulseError {
    /// A batch, frame or paired column has an incompatible length.
    InvalidBatchLength {
        /// Batch unit or required column length.
        expected: usize,
        /// Number of supplied elements.
        actual: usize,
    },
    /// Queue full, collision with a pinned loan, or identifier exhaustion.
    Full,
    /// A component reports this many lost batches. Built-in queues expose skips separately.
    Dropped(usize),
    /// Peer closed, or the downstream sink stopped accepting frames.
    Disconnected,
    /// Unexpected signal, spectrum or state length, or unallocated DSP stage.
    DspLengthMismatch,
}

impl Display for AllocError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPowerOfTwo { field, value } => {
                write!(f, "{field} must be a nonzero power of two, got {value}")
            }
            Self::InvalidWindow { size, hop } => {
                write!(f, "invalid window size {size} with hop {hop}")
            }
            Self::InvalidCapacity {
                requested,
                min_required,
            } => write!(
                f,
                "unsupported capacity {requested} (minimum {min_required})"
            ),
            Self::BelowOsPageGranularity { bytes, min_bytes } => {
                write!(f, "{bytes} bytes below page minimum {min_bytes}")
            }
            Self::VmMappingFailed => f.write_str("memory allocation or mapping failed"),
        }
    }
}
impl Display for PulseError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBatchLength { expected, actual } => {
                write!(f, "invalid length {actual} for batch size {expected}")
            }
            Self::Full => f.write_str("buffer full"),
            Self::Dropped(n) => write!(f, "dropped {n} batches"),
            Self::Disconnected => f.write_str("disconnected"),
            Self::DspLengthMismatch => f.write_str("DSP length mismatch"),
        }
    }
}
impl core::error::Error for AllocError {}
impl core::error::Error for PulseError {}
