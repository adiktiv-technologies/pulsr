use super::DynamicBandStage;
use pulsr::{AllocError, PulseError, SliceFamily, Stage, WindowedFamily, WindowedSlice};

pub struct WindowProjection(pub DynamicBandStage);
impl Stage<WindowedFamily<f32>> for WindowProjection {
    type Out = SliceFamily<f32>;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        self.0.allocate(batch_size)
    }
    fn process<'a, F>(
        &mut self,
        input: WindowedSlice<'a, f32>,
        next: &mut F,
    ) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(&'b [f32]) -> Result<(), PulseError>,
    {
        self.0.process(input.values, next)
    }
}
