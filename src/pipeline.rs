use crate::{
    geometry, power, AllocError, BackpressurePolicy, FrameFamily, LocalBipBuffer, PulseError,
    SliceFamily, TrackedSliceFamily,
};
use core::marker::PhantomData;

pub trait Stage<In: FrameFamily> {
    type Out: FrameFamily;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError>;
    fn process<'in_lt, F>(
        &mut self,
        input: In::Frame<'in_lt>,
        next: &mut F,
    ) -> Result<(), PulseError>
    where
        F: for<'out_lt> FnMut(<Self::Out as FrameFamily>::Frame<'out_lt>) -> Result<(), PulseError>;
}
pub trait Sink<In: FrameFamily> {
    fn send<'a>(&mut self, item: In::Frame<'a>) -> Result<(), PulseError>;
}
pub struct FnSink<F>(pub F);
impl<I: FrameFamily, F> Sink<I> for FnSink<F>
where
    F: for<'a> FnMut(I::Frame<'a>) -> Result<(), PulseError>,
{
    #[inline(always)]
    fn send<'a>(&mut self, item: I::Frame<'a>) -> Result<(), PulseError> {
        (self.0)(item)
    }
}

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

pub struct Chain<S1, S2>(pub S1, pub S2);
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

/// First stage of both channels. Only ingress is constrained to whole batches.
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
        next(input)
    }
}

pub struct Builder<In: FrameFamily, St: Stage<In> = Validate, Sk = ()> {
    stage: St,
    sink: Sk,
    batch_size: usize,
    capacity: usize,
    _marker: PhantomData<In>,
}
pub fn channel<T: 'static>(batch_size: usize, capacity: usize) -> Builder<SliceFamily<T>> {
    builder(batch_size, capacity)
}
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
        _marker: PhantomData,
    }
}
impl<I: FrameFamily, S: Stage<I>, K> Builder<I, S, K> {
    pub const fn batch_size(&self) -> usize {
        self.batch_size
    }
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
}
impl<I: FrameFamily, S: Stage<I>> Builder<I, S> {
    pub fn stage<N: Stage<S::Out>>(self, next: N) -> Builder<I, Chain<S, N>> {
        Builder {
            stage: Chain(self.stage, next),
            sink: (),
            batch_size: self.batch_size,
            capacity: self.capacity,
            _marker: PhantomData,
        }
    }
    pub fn sink<K: Sink<S::Out>>(self, sink: K) -> Builder<I, S, K> {
        Builder {
            stage: self.stage,
            sink,
            batch_size: self.batch_size,
            capacity: self.capacity,
            _marker: PhantomData,
        }
    }
}
impl<I: FrameFamily, S: Stage<I>, K: Sink<S::Out>> Builder<I, S, K> {
    pub fn build(mut self) -> Result<Pipeline<I, S, K>, AllocError> {
        geometry(self.batch_size, self.capacity)?;
        self.stage.allocate(self.batch_size)?;
        Ok(Pipeline {
            stage: self.stage,
            sink: self.sink,
            batch_size: self.batch_size,
            capacity: self.capacity,
            _marker: PhantomData,
        })
    }
}

pub struct Pipeline<In: FrameFamily, St: Stage<In>, Sk: Sink<St::Out>> {
    stage: St,
    sink: Sk,
    batch_size: usize,
    capacity: usize,
    _marker: PhantomData<In>,
}
impl<I: FrameFamily, S: Stage<I>, K: Sink<S::Out>> Pipeline<I, S, K> {
    pub const fn batch_size(&self) -> usize {
        self.batch_size
    }
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
    pub fn sink(&self) -> &K {
        &self.sink
    }
    pub fn sink_mut(&mut self) -> &mut K {
        &mut self.sink
    }
    pub fn into_sink(self) -> K {
        self.sink
    }
    #[inline(always)]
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
