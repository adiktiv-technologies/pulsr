use crate::{
    aligned::Aligned, fft::validate_size, simd, AllocError, Complex, PulseError, SliceFamily,
    SpectrumFamily, Stage, TrackedSlice, TrackedSliceFamily, WindowedSpectrum,
};
use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Band aggregation of unnormalized one-sided bins. *Available on crate feature `fft` only.*
pub enum ReductionMode {
    /// Sum of squared complex magnitudes.
    PowerSum,
    /// Mean squared complex magnitude per bin.
    PowerMean,
    /// Square root of the mean squared magnitude.
    RmsMagnitude,
}

struct Bands {
    offsets: Vec<usize>,
    power: Aligned<f32>,
    output: Aligned<f32>,
}

/// Proportional contiguous bands including DC and Nyquist.
/// *Available on crate feature `fft` only.* Output dimension need not be a power of two.
pub struct SpectralReductionStage {
    size: usize,
    dim: usize,
    mode: ReductionMode,
    bands: Option<Bands>,
}
impl SpectralReductionStage {
    /// Configures D equal-proportion bands for an N-point real FFT.
    pub fn new(fft_size: usize, target_dim: usize, mode: ReductionMode) -> Self {
        Self {
            size: fft_size,
            dim: target_dim,
            mode,
            bands: None,
        }
    }
    /// Transform size N.
    pub const fn fft_size(&self) -> usize {
        self.size
    }
    /// Required input length N/2 + 1.
    pub const fn num_bins(&self) -> usize {
        self.size / 2 + 1
    }
    /// Number of real output bands.
    pub const fn target_dim(&self) -> usize {
        self.dim
    }
    /// Selected band aggregation.
    pub const fn mode(&self) -> ReductionMode {
        self.mode
    }
    /// Diagnostic result address, null before allocation.
    pub fn output_ptr(&self) -> *const f32 {
        self.bands
            .as_ref()
            .map_or(core::ptr::null(), |b| b.output.as_ptr())
    }
    /// Computes band offsets and reserves energy and output storage.
    ///
    /// # Errors
    /// `NotPowerOfTwo` for invalid N, `InvalidCapacity` for N < 2, invalid D or unsupported layout, or an allocation error.
    pub fn allocate(&mut self, _batch_size: usize) -> Result<(), AllocError> {
        validate_size(self.size)?;
        let k = self.num_bins();
        if self.dim == 0 {
            return Err(AllocError::InvalidCapacity {
                requested: 0,
                min_required: 1,
            });
        }
        if self.dim > k {
            return Err(AllocError::InvalidCapacity {
                requested: k,
                min_required: self.dim,
            });
        }
        let mut offsets = Vec::new();
        offsets
            .try_reserve_exact(self.dim + 1)
            .map_err(|_| AllocError::InvalidCapacity {
                requested: self.dim,
                min_required: 1,
            })?;
        // Widen only the intermediate product; the resulting index is at most k.
        for i in 0..=self.dim {
            offsets.push(((i as u128 * k as u128) / self.dim as u128) as usize)
        }
        self.bands = Some(Bands {
            offsets,
            power: Aligned::from_fn(k, |_| 0.)?,
            output: Aligned::from_fn(self.dim, |_| 0.)?,
        });
        Ok(())
    }
    fn reduce(&mut self, bins: &[Complex<f32>]) -> Result<&[f32], PulseError> {
        if bins.len() != self.num_bins() {
            return Err(PulseError::DspLengthMismatch);
        }
        let bands = self.bands.as_mut().ok_or(PulseError::DspLengthMismatch)?;
        // SAFETY: num_complex::Complex<f32> is repr(C) with adjacent re, im
        // floats, same size/alignment as [f32; 2]. The view is read-only.
        let pairs =
            unsafe { core::slice::from_raw_parts(bins.as_ptr().cast::<[f32; 2]>(), bins.len()) };
        let power = bands.power.values_mut();
        simd::power_f32(pairs, power);
        let output = bands.output.values_mut();
        for (dst, range) in output.iter_mut().zip(bands.offsets.windows(2)) {
            let band = &power[range[0]..range[1]];
            let sum = band.iter().sum::<f32>();
            *dst = match self.mode {
                ReductionMode::PowerSum => sum,
                ReductionMode::PowerMean => sum / band.len() as f32,
                ReductionMode::RmsMagnitude => (sum / band.len() as f32).sqrt(),
            };
        }
        Ok(output)
    }
}
impl Stage<SpectrumFamily<f32>> for SpectralReductionStage {
    type Out = TrackedSliceFamily<f32>;
    fn allocate(&mut self, b: usize) -> Result<(), AllocError> {
        Self::allocate(self, b)
    }
    fn process<'a, F>(
        &mut self,
        input: WindowedSpectrum<'a, f32>,
        next: &mut F,
    ) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(TrackedSlice<'b, f32>) -> Result<(), PulseError>,
    {
        next(TrackedSlice {
            meta: input.meta,
            values: self.reduce(input.bins)?,
        })
    }
}
impl Stage<SliceFamily<Complex<f32>>> for SpectralReductionStage {
    type Out = SliceFamily<f32>;
    fn allocate(&mut self, b: usize) -> Result<(), AllocError> {
        Self::allocate(self, b)
    }
    fn process<'a, F>(&mut self, input: &'a [Complex<f32>], next: &mut F) -> Result<(), PulseError>
    where
        F: for<'b> FnMut(&'b [f32]) -> Result<(), PulseError>,
    {
        next(self.reduce(input)?)
    }
}
