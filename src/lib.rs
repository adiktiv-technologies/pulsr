#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
#![doc = include_str!("../README.md")]

extern crate alloc;
mod buffer;
mod error;
mod frame;
mod pipeline;
mod window;

#[cfg(feature = "timeseries")]
pub use buffer::LocalSoaBipBuffer;
#[cfg(feature = "timeseries")]
pub use frame::{SoaFamily, SoaSlice};
pub use frame::{WindowedFamily, WindowedSlice};
#[cfg(feature = "timeseries")]
pub use pipeline::channel_soa;
pub use window::{Bypassable, StageMode, WindowInput, WindowStage};

pub use buffer::{BackpressurePolicy, LocalBipBuffer};
pub use error::{AllocError, PulseError};
pub use frame::{BatchMeta, FrameFamily, SliceFamily, TrackedSlice, TrackedSliceFamily};
pub use pipeline::{
    channel, channel_tracked, Builder, Chain, FnSink, PassThrough, Pipeline, Sink, Stage, Validate,
    WindowBuilder,
};

fn power(field: &'static str, value: usize) -> Result<(), AllocError> {
    if value.is_power_of_two() {
        Ok(())
    } else {
        Err(AllocError::NotPowerOfTwo { field, value })
    }
}

fn geometry(batch_size: usize, capacity: usize) -> Result<(), AllocError> {
    power("batch_size", batch_size)?;
    power("capacity", capacity)?;
    if capacity < batch_size {
        return Err(AllocError::InvalidCapacity {
            requested: capacity,
            min_required: batch_size,
        });
    }
    Ok(())
}
