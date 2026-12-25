//! Internal DSP kernels. Pairs are interleaved real/imaginary samples.
#![deny(unsafe_op_in_unsafe_fn)]

/// Scalar window reference. All three lengths must match.
pub fn window_scalar(input: &[f32], weights: &[f32], out: &mut [f32]) {
    assert_eq!(input.len(), out.len());
    assert_eq!(weights.len(), out.len());
    for ((dst, x), w) in out.iter_mut().zip(input).zip(weights) {
        *dst = x * w;
    }
}
/// Scalar squared magnitude reference. Lengths must match.
pub fn power_scalar(bins: &[[f32; 2]], out: &mut [f32]) {
    assert_eq!(bins.len(), out.len());
    for (dst, [re, im]) in out.iter_mut().zip(bins) {
        *dst = re * re + im * im;
    }
}

/// Multiplies equal-length slices, using vector operations where available.
pub fn apply_window_f32(input: &[f32], weights: &[f32], out: &mut [f32]) {
    assert_eq!(input.len(), out.len());
    assert_eq!(weights.len(), out.len());
    let n = arch::window(input, weights, out);
    window_scalar(&input[n..], &weights[n..], &mut out[n..]);
}
/// Writes one squared magnitude per real/imaginary pair. Lengths must match.
pub fn power_f32(bins: &[[f32; 2]], out: &mut [f32]) {
    assert_eq!(bins.len(), out.len());
    let n = arch::power(bins, out);
    power_scalar(&bins[n..], &mut out[n..]);
}

#[cfg(all(feature = "simd", target_arch = "aarch64", target_feature = "neon"))]
mod arch {
    use core::arch::aarch64::*;
    pub(super) fn window(input: &[f32], weights: &[f32], out: &mut [f32]) -> usize {
        let mut i = 0;
        while i + 4 <= out.len() {
            // SAFETY: NEON is enabled. Caller checked equal lengths, four lanes
            // remain in all slices, and the exclusive output cannot alias inputs.
            unsafe {
                let x = vld1q_f32(input.as_ptr().add(i));
                let w = vld1q_f32(weights.as_ptr().add(i));
                vst1q_f32(out.as_mut_ptr().add(i), vmulq_f32(x, w));
            }
            i += 4;
        }
        i
    }
    pub(super) fn power(bins: &[[f32; 2]], out: &mut [f32]) -> usize {
        let mut i = 0;
        while i + 4 <= out.len() {
            // SAFETY: NEON is enabled. Four checked pairs provide eight adjacent
            // floats for the deinterleaving load, with four disjoint output lanes.
            unsafe {
                let x = vld2q_f32(bins.as_ptr().add(i).cast());
                vst1q_f32(
                    out.as_mut_ptr().add(i),
                    vaddq_f32(vmulq_f32(x.0, x.0), vmulq_f32(x.1, x.1)),
                );
            }
            i += 4;
        }
        i
    }
}

#[cfg(all(feature = "simd", target_arch = "x86_64", target_feature = "sse2"))]
mod arch {
    use core::arch::x86_64::*;
    fn avx2() -> bool {
        #[cfg(feature = "std")]
        {
            std::is_x86_feature_detected!("avx2")
        }
        #[cfg(not(feature = "std"))]
        {
            cfg!(target_feature = "avx2")
        }
    }
    pub(super) fn window(input: &[f32], weights: &[f32], out: &mut [f32]) -> usize {
        // SAFETY: the feature check guards the AVX2 call. Lengths match.
        let mut i = if avx2() {
            unsafe { window8(input, weights, out) }
        } else {
            0
        };
        while i + 4 <= out.len() {
            // SAFETY: SSE2 enabled, four remaining floats per slice, unaligned loads.
            unsafe {
                let x = _mm_loadu_ps(input.as_ptr().add(i));
                let w = _mm_loadu_ps(weights.as_ptr().add(i));
                _mm_storeu_ps(out.as_mut_ptr().add(i), _mm_mul_ps(x, w));
            }
            i += 4;
        }
        i
    }
    pub(super) fn power(bins: &[[f32; 2]], out: &mut [f32]) -> usize {
        // SAFETY: AVX2 is checked before the call. One pair per output.
        let mut i = if avx2() {
            unsafe { power8(bins, out) }
        } else {
            0
        };
        while i + 4 <= out.len() {
            // SAFETY: SSE2 enabled, four complete pairs and four output slots.
            unsafe {
                let p = bins.as_ptr().add(i).cast::<f32>();
                let a = _mm_loadu_ps(p);
                let b = _mm_loadu_ps(p.add(4));
                let re = _mm_shuffle_ps::<0x88>(a, b);
                let im = _mm_shuffle_ps::<0xdd>(a, b);
                _mm_storeu_ps(
                    out.as_mut_ptr().add(i),
                    _mm_add_ps(_mm_mul_ps(re, re), _mm_mul_ps(im, im)),
                );
            }
            i += 4;
        }
        i
    }
    #[target_feature(enable = "avx2")]
    unsafe fn window8(input: &[f32], weights: &[f32], out: &mut [f32]) -> usize {
        let mut i = 0;
        while i + 8 <= out.len() {
            // SAFETY: caller checked AVX2 and lengths. Eight disjoint output lanes.
            unsafe {
                let x = _mm256_loadu_ps(input.as_ptr().add(i));
                let w = _mm256_loadu_ps(weights.as_ptr().add(i));
                _mm256_storeu_ps(out.as_mut_ptr().add(i), _mm256_mul_ps(x, w));
            }
            i += 8;
        }
        i
    }
    #[target_feature(enable = "avx2")]
    unsafe fn power8(bins: &[[f32; 2]], out: &mut [f32]) -> usize {
        let mut i = 0;
        while i + 8 <= out.len() {
            // SAFETY: AVX2 and lengths checked. The two loads span eight whole
            // pairs. Permute the horizontal sums back into increasing bin order.
            unsafe {
                let p = bins.as_ptr().add(i).cast::<f32>();
                let a = _mm256_loadu_ps(p);
                let b = _mm256_loadu_ps(p.add(8));
                let sums = _mm256_hadd_ps(_mm256_mul_ps(a, a), _mm256_mul_ps(b, b));
                let ordered = _mm256_permute4x64_pd::<0xd8>(_mm256_castps_pd(sums));
                _mm256_storeu_ps(out.as_mut_ptr().add(i), _mm256_castpd_ps(ordered));
            }
            i += 8;
        }
        i
    }
}

#[cfg(not(all(
    feature = "simd",
    any(
        all(target_arch = "aarch64", target_feature = "neon"),
        all(target_arch = "x86_64", target_feature = "sse2")
    )
)))]
mod arch {
    // No vector prefix: the scalar tail handles the entire slice.
    pub(super) fn window(_: &[f32], _: &[f32], _: &mut [f32]) -> usize {
        0
    }
    pub(super) fn power(_: &[[f32; 2]], _: &mut [f32]) -> usize {
        0
    }
}
