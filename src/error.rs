use core::fmt::{self, Display, Formatter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocError {
    NotPowerOfTwo {
        field: &'static str,
        value: usize,
    },
    InvalidWindow {
        size: usize,
        hop: usize,
    },
    InvalidCapacity {
        requested: usize,
        min_required: usize,
    },
    BelowOsPageGranularity {
        bytes: usize,
        min_bytes: usize,
    },
    VmMappingFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PulseError {
    InvalidBatchLength { expected: usize, actual: usize },
    Full,
    Dropped(usize),
    Disconnected,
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
