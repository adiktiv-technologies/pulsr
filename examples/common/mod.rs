use pulsr::{AllocError, PulseError, SliceFamily, Stage};

pub struct DynamicBandStage {
    target_dim: usize,
    output: Vec<f32>,
}
impl DynamicBandStage {
    pub fn new(target_dim: usize) -> Self {
        Self {
            target_dim,
            output: Vec::new(),
        }
    }
}
impl Stage<SliceFamily<f32>> for DynamicBandStage {
    type Out = SliceFamily<f32>;
    fn allocate(&mut self, batch_size: usize) -> Result<(), AllocError> {
        if !batch_size.is_power_of_two() {
            return Err(AllocError::NotPowerOfTwo {
                field: "batch_size",
                value: batch_size,
            });
        }
        if self.target_dim == 0 {
            return Err(AllocError::InvalidCapacity {
                requested: 0,
                min_required: 1,
            });
        }
        let mut output = Vec::new();
        output
            .try_reserve_exact(self.target_dim)
            .map_err(|_| AllocError::InvalidCapacity {
                requested: self.target_dim,
                min_required: 1,
            })?;
        output.resize(self.target_dim, 0.);
        self.output = output;
        Ok(())
    }
    fn process<'a, F>(&mut self, input: &'a [f32], next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(&'b [f32]) -> Result<(), PulseError>,
    {
        if input.is_empty() || self.output.is_empty() {
            return Err(PulseError::DspLengthMismatch);
        }
        // Fold samples into cyclic bands for each incoming frame.
        self.output.fill(0.);
        for (i, value) in input.iter().enumerate() {
            self.output[i % self.target_dim] += value;
        }
        next(&self.output)
    }
}
