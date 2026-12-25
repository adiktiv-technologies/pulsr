use crate::{
    power, AllocError, BackpressurePolicy, FrameFamily, LocalBipBuffer, PulseError, SliceFamily,
    TrackedSliceFamily, WindowInput, WindowStage,
};
#[cfg(feature = "timeseries")]
use crate::{LocalSoaBipBuffer, SoaFamily};
use core::marker::PhantomData;

/// Two-phase transform. Reserve storage before processing borrowed frames.
pub trait Stage<In: FrameFamily> {
    /// Family of frames loaned to the next stage.
    type Out: FrameFamily;
    /// Prepares reusable storage using the original ingestion size B.
    ///
    /// # Errors
    /// Returns validation or allocation errors from this or any chained stage.
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError>;
    /// Loans zero or more outputs to next, without retaining the input.
    ///
    /// # Errors
    /// Propagates invalid length, unprepared DSP state or the first downstream error.
    fn process<'in_lt, F>(
        &mut self,
        input: In::Frame<'in_lt>,
        next: &mut F,
    ) -> Result<(), PulseError>
    where
        F: for<'out_lt> FnMut(<Self::Out as FrameFamily>::Frame<'out_lt>) -> Result<(), PulseError>;
}
/// Synchronous consumer that cannot retain a borrowed input frame.
pub trait Sink<In: FrameFamily> {
    /// Accepts a frame for the duration of the call.
    ///
    /// # Errors
    /// Propagates a consumer failure, including `DspLengthMismatch` for an invalid state dimension.
    fn send<'a>(&mut self, item: In::Frame<'a>) -> Result<(), PulseError>;
}
/// Wraps a fallible closure as a synchronous sink.
pub struct FnSink<F>(#[doc = "The callable consumer."] pub F);
impl<I: FrameFamily, F> Sink<I> for FnSink<F>
where
    F: for<'a> FnMut(I::Frame<'a>) -> Result<(), PulseError>,
{
    #[inline(always)]
    fn send<'a>(&mut self, item: I::Frame<'a>) -> Result<(), PulseError> {
        (self.0)(item)
    }
}

/// Forwards each input unchanged.
pub struct PassThrough;
impl<I: FrameFamily> Stage<I> for PassThrough {
    type Out = I;
    #[inline(always)]
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        power("batch_size", batch_size)
    }
    #[inline(always)]
    fn process<'a, F>(&mut self, input: I::Frame<'a>, next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(I::Frame<'b>) -> Result<(), PulseError>,
    {
        next(input)
    }
}

/// Sequential composition. The first output family must match the second input.
pub struct Chain<S1, S2>(
    #[doc = "First transform."] pub S1,
    #[doc = "Second transform."] pub S2,
);
impl<I: FrameFamily, S1: Stage<I>, S2: Stage<S1::Out>> Stage<I> for Chain<S1, S2> {
    type Out = S2::Out;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        power("batch_size", batch_size)?;
        self.0.allocate(batch_size)?;
        self.1.allocate(batch_size)
    }
    #[inline(always)]
    fn process<'a, F>(&mut self, input: I::Frame<'a>, next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(<Self::Out as FrameFamily>::Frame<'b>) -> Result<(), PulseError>,
    {
        self.0.process(input, &mut |mid| self.1.process(mid, next))
    }
}

trait Input: FrameFamily {
    fn len(frame: &Self::Frame<'_>) -> usize;
    fn validate_columns(_: &Self::Frame<'_>) -> Result<(), PulseError> {
        Ok(())
    }
}
impl<T: 'static> Input for SliceFamily<T> {
    fn len(frame: &Self::Frame<'_>) -> usize {
        frame.len()
    }
}
impl<T: 'static> Input for TrackedSliceFamily<T> {
    fn len(frame: &Self::Frame<'_>) -> usize {
        frame.values.len()
    }
}

#[cfg(feature = "timeseries")]
impl<T: 'static> Input for SoaFamily<T> {
    fn len(frame: &Self::Frame<'_>) -> usize {
        frame.values.len()
    }
    fn validate_columns(frame: &Self::Frame<'_>) -> Result<(), PulseError> {
        if frame.timestamps.len() != frame.values.len() {
            return Err(PulseError::InvalidBatchLength {
                expected: frame.values.len(),
                actual: frame.timestamps.len(),
            });
        }
        Ok(())
    }
}

/// First stage of all channels. Only ingress is constrained to whole batches.
pub struct Validate(usize);
impl<I: Input> Stage<I> for Validate {
    type Out = I;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        power("batch_size", batch_size)?;
        self.0 = batch_size;
        Ok(())
    }
    #[inline(always)]
    fn process<'a, F>(&mut self, input: I::Frame<'a>, next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(I::Frame<'b>) -> Result<(), PulseError>,
    {
        let actual = I::len(&input);
        if actual == 0 || actual % self.0 != 0 {
            return Err(PulseError::InvalidBatchLength {
                expected: self.0,
                actual,
            });
        }
        I::validate_columns(&input)?;
        next(input)
    }
}

/// Typed pipeline under construction. No queue is created implicitly.
pub struct Builder<In: FrameFamily, St: Stage<In> = Validate, Sk = ()> {
    stage: St,
    sink: Sk,
    batch_size: usize,
    capacity: usize,
    min_capacity: usize,
    frame_size: usize,
    _marker: PhantomData<In>,
}
/// Starts a raw channel. Validation of B and C is deferred to build.
pub fn channel<T: 'static>(batch_size: usize, capacity: usize) -> Builder<SliceFamily<T>> {
    builder(batch_size, capacity)
}
/// Starts a channel carrying batch and time bounds. Geometry is checked at build.
pub fn channel_tracked<T: 'static>(
    batch_size: usize,
    capacity: usize,
) -> Builder<TrackedSliceFamily<T>> {
    builder(batch_size, capacity)
}
fn builder<I: Input>(batch_size: usize, capacity: usize) -> Builder<I> {
    Builder {
        stage: Validate(batch_size),
        sink: (),
        batch_size,
        capacity,
        min_capacity: batch_size,
        frame_size: batch_size,
        _marker: PhantomData,
    }
}
impl<I: FrameFamily, S: Stage<I>, K> Builder<I, S, K> {
    /// Original input batch length B in samples.
    pub const fn batch_size(&self) -> usize {
        self.batch_size
    }
    /// Logical queue capacity C in samples.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
}
impl<I: FrameFamily, S: Stage<I>> Builder<I, S> {
    /// Appends a transform. Custom stages preserve the builder's frame-size hint.
    pub fn stage<N: Stage<S::Out>>(self, next: N) -> Builder<I, Chain<S, N>> {
        Builder {
            stage: Chain(self.stage, next),
            sink: (),
            batch_size: self.batch_size,
            capacity: self.capacity,
            min_capacity: self.min_capacity,
            frame_size: self.frame_size,
            _marker: PhantomData,
        }
    }
    /// Attaches the final consumer. Call build to initialize the stages.
    pub fn sink<K: Sink<S::Out>>(self, sink: K) -> Builder<I, S, K> {
        Builder {
            stage: self.stage,
            sink,
            batch_size: self.batch_size,
            capacity: self.capacity,
            min_capacity: self.min_capacity,
            frame_size: self.frame_size,
            _marker: PhantomData,
        }
    }
}
impl<I: FrameFamily, S: Stage<I>, K: Sink<S::Out>> Builder<I, S, K> {
    /// Validates B and C, allocates stages and checks minimum capacity.
    ///
    /// # Errors
    /// `NotPowerOfTwo` for invalid geometry, stage allocation errors, or `InvalidCapacity` if C is below B or a declared window size.
    pub fn build(mut self) -> Result<Pipeline<I, S, K>, AllocError> {
        power("batch_size", self.batch_size)?;
        power("capacity", self.capacity)?;
        self.stage.allocate(self.batch_size)?;
        if self.capacity < self.min_capacity {
            return Err(AllocError::InvalidCapacity {
                requested: self.capacity,
                min_required: self.min_capacity,
            });
        }
        Ok(Pipeline {
            stage: self.stage,
            sink: self.sink,
            batch_size: self.batch_size,
            capacity: self.capacity,
            _marker: PhantomData,
        })
    }
}

/// Initialized synchronous transform chain with its final sink.
pub struct Pipeline<In: FrameFamily, St: Stage<In>, Sk: Sink<St::Out>> {
    stage: St,
    sink: Sk,
    batch_size: usize,
    capacity: usize,
    _marker: PhantomData<In>,
}
impl<I: FrameFamily, S: Stage<I>, K: Sink<S::Out>> Pipeline<I, S, K> {
    /// Original input batch length B in samples.
    pub const fn batch_size(&self) -> usize {
        self.batch_size
    }
    /// Logical queue capacity C in samples.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
    /// Borrows the processing chain for inspection.
    pub fn stage(&self) -> &S {
        &self.stage
    }
    /// Borrows the processing chain mutably for mode changes or reset.
    pub fn stage_mut(&mut self) -> &mut S {
        &mut self.stage
    }
    /// Borrows the consumer, for example to poll its latest state.
    pub fn sink(&self) -> &K {
        &self.sink
    }
    /// Borrows the consumer mutably, for example to clear its latest value.
    pub fn sink_mut(&mut self) -> &mut K {
        &mut self.sink
    }
    /// Consumes the pipeline and returns its final consumer.
    pub fn into_sink(self) -> K {
        self.sink
    }
    #[inline(always)]
    /// Processes a nonempty multiple of B and delivers all resulting frames.
    ///
    /// # Errors
    /// `InvalidBatchLength` for invalid input or unequal columns. Propagates the first stage or sink failure without rolling back previous outputs.
    pub fn push<'a>(&mut self, input: I::Frame<'a>) -> Result<(), PulseError> {
        self.stage.process(input, &mut |out| self.sink.send(out))
    }
}
impl<I: FrameFamily, S: Stage<I>, K: Sink<S::Out>> Sink<I> for Pipeline<I, S, K> {
    #[inline(always)]
    fn send<'a>(&mut self, item: I::Frame<'a>) -> Result<(), PulseError> {
        self.push(item)
    }
}

macro_rules! buffer_helper {
    ($family:ident) => {
        impl<T: Copy + 'static, S: Stage<$family<T>>, K> Builder<$family<T>, S, K> {
            /// Creates a matching local queue with this builder's B and C.
            ///
            /// # Errors
            /// Returns an error for invalid B or C, a zero-sized element, layout overflow, or a null allocation.
            pub fn allocate_local_buffer(
                &self,
                policy: BackpressurePolicy,
            ) -> Result<LocalBipBuffer<T>, AllocError> {
                LocalBipBuffer::allocate(self.batch_size, self.capacity, policy)
            }
        }
    };
}
buffer_helper!(SliceFamily);
buffer_helper!(TrackedSliceFamily);

#[cfg(feature = "timeseries")]
/// Starts a paired timestamp/value channel. *Available on crate feature `timeseries` only.*
pub fn channel_soa<T: 'static>(batch_size: usize, capacity: usize) -> Builder<SoaFamily<T>> {
    builder(batch_size, capacity)
}

#[cfg(feature = "timeseries")]
impl<T: Copy + 'static, S: Stage<SoaFamily<T>>, K> Builder<SoaFamily<T>, S, K> {
    /// Creates a matching paired local queue. *Available on crate feature `timeseries` only.*
    ///
    /// # Errors
    /// Returns an error for invalid B or C, a zero-sized element, layout overflow, or a null allocation.
    pub fn allocate_local_soa_buffer(
        &self,
        policy: BackpressurePolicy,
    ) -> Result<LocalSoaBipBuffer<T>, AllocError> {
        LocalSoaBipBuffer::allocate(self.batch_size, self.capacity, policy)
    }
}

impl<I: FrameFamily, S: Stage<I>, K> Builder<I, S, K>
where
    S::Out: WindowInput,
    WindowStage<<S::Out as WindowInput>::Sample>: Stage<S::Out>,
{
    /// Appends a sliding window. Build validates H ≤ N ≤ C and power-of-two dimensions.
    pub fn window(self, size: usize, hop: usize) -> WindowBuilder<I, S, K> {
        Builder {
            stage: Chain(self.stage, WindowStage::new(size, hop)),
            sink: self.sink,
            batch_size: self.batch_size,
            capacity: self.capacity,
            min_capacity: self.min_capacity.max(size),
            frame_size: size,
            _marker: PhantomData,
        }
    }
}

/// Inferred builder type after appending a window.
pub type WindowBuilder<I, S, K> =
    Builder<I, Chain<S, WindowStage<<<S as Stage<I>>::Out as WindowInput>::Sample>>, K>;

#[cfg(feature = "fft")]
use crate::{RealFftStage, ReductionMode, SpectralReductionStage, WindowFn};

#[cfg(feature = "fft")]
impl<I: FrameFamily, S: Stage<I>, K> Builder<I, S, K> {
    fn append<N: Stage<S::Out>>(self, next: N, frame_size: usize) -> Builder<I, Chain<S, N>, K> {
        Builder {
            stage: Chain(self.stage, next),
            sink: self.sink,
            batch_size: self.batch_size,
            capacity: self.capacity,
            min_capacity: self.min_capacity,
            frame_size,
            _marker: PhantomData,
        }
    }
    /// Appends a real FFT of the current frame size. *Available on crate feature `fft` only.*
    pub fn fft_real(self, window_fn: WindowFn) -> Builder<I, Chain<S, RealFftStage>, K>
    where
        RealFftStage: Stage<S::Out>,
    {
        let size = self.frame_size;
        self.append(RealFftStage::new(size, window_fn), size)
    }
    /// Appends D contiguous bands where 1 ≤ D ≤ N/2 + 1. *Available on crate feature `fft` only.*
    pub fn reduce_spectrum(
        self,
        target_dim: usize,
        mode: ReductionMode,
    ) -> Builder<I, Chain<S, SpectralReductionStage>, K>
    where
        SpectralReductionStage: Stage<S::Out>,
    {
        let next = SpectralReductionStage::new(self.frame_size, target_dim, mode);
        self.append(next, target_dim)
    }
}

#[cfg(all(feature = "spsc", target_has_atomic = "ptr"))]
mod channels {
    use super::*;
    use crate::{spsc_channel, SpscConsumer, SpscProducer};
    #[cfg(feature = "timeseries")]
    use crate::{spsc_soa_channel, SpscSoaConsumer, SpscSoaProducer};

    macro_rules! helper {
        ($family:ident,$method:ident,$create:ident,$tx:ident,$rx:ident,$description:literal) => {
            impl<T: Copy + 'static, S: Stage<$family<T>>, K> Builder<$family<T>, S, K> {
                #[doc=$description]
                ///
                /// # Errors
                /// Returns an error for invalid geometry, zero-sized elements, layout overflow, or allocation failure.
                pub fn $method(
                    &self,
                    policy: BackpressurePolicy,
                ) -> Result<($tx<T>, $rx<T>), AllocError> {
                    $create(self.batch_size, self.capacity, policy)
                }
            }
            impl<T: Copy + 'static, S: Stage<$family<T>>, K: Sink<S::Out>>
                Pipeline<$family<T>, S, K>
            {
                #[doc=$description]
                ///
                /// # Errors
                /// Returns an error for zero-sized elements, layout overflow, or allocation failure.
                pub fn $method(
                    &self,
                    policy: BackpressurePolicy,
                ) -> Result<($tx<T>, $rx<T>), AllocError> {
                    $create(self.batch_size, self.capacity, policy)
                }
            }
        };
    }
    helper!(
        SliceFamily,
        allocate_spsc_channel,
        spsc_channel,
        SpscProducer,
        SpscConsumer,
        "Allocates a matching scalar pair. *Available on crate feature `spsc` only.*"
    );
    helper!(
        TrackedSliceFamily,
        allocate_spsc_channel,
        spsc_channel,
        SpscProducer,
        SpscConsumer,
        "Allocates a matching tracked pair. *Available on crate feature `spsc` only.*"
    );
    #[cfg(feature = "timeseries")]
    helper!(
        SoaFamily,
        allocate_spsc_soa_channel,
        spsc_soa_channel,
        SpscSoaProducer,
        SpscSoaConsumer,
        "Allocates a matching pair. *Available on crate features `spsc` and `timeseries` only.*"
    );
}
