use pulsr::simd::*;

#[test]
fn scalar_parity() {
    for n in [1, 3, 7, 15, 64, 256, 512, 1024, 4096] {
        let values: Vec<_> = (0..=n)
            .map(|i| ((i * 31 % 89) as f32 - 44.) / 45.)
            .collect();
        let weights: Vec<_> = (0..n).map(|i| i as f32 / n as f32).collect();
        let mut expected = vec![0.; n];
        let mut actual = vec![0.; n];
        window_scalar(&values[1..], &weights, &mut expected);
        apply_window_f32(&values[1..], &weights, &mut actual);
        for (a, b) in actual.iter().zip(expected) {
            assert!((a - b).abs() <= 1e-5);
        }
        let k = n / 2 + 1;
        let bins: Vec<_> = (0..k).map(|i| [values[i], values[n - i]]).collect();
        let mut reference = vec![0.; k];
        let mut powers = vec![0.; k];
        power_scalar(&bins, &mut reference);
        power_f32(&bins, &mut powers);
        for (a, b) in powers.iter().zip(&reference) {
            assert!((a - b).abs() <= 1e-5);
        }
        for d in [1, 17, 64, 97, 128, 256].into_iter().filter(|d| *d <= k) {
            for i in 0..d {
                let r = i * k / d..(i + 1) * k / d;
                assert!(
                    (powers[r.clone()].iter().sum::<f32>() - reference[r].iter().sum::<f32>())
                        .abs()
                        <= 1e-5
                );
            }
        }
    }
}

#[cfg(feature = "simd")]
#[test]
fn aligned() {
    let s = pulsr::LatestStateSink::<f32>::allocate(97).unwrap();
    assert_eq!(s.as_ptr() as usize % 64, 0);
    #[cfg(feature = "fft")]
    {
        use pulsr::*;
        let mut fft = RealFftStage::new(512, WindowFn::Hann);
        let mut reduction = SpectralReductionStage::new(512, 97, ReductionMode::PowerSum);
        fft.allocate(256).unwrap();
        reduction.allocate(256).unwrap();
        for p in [fft.weights_ptr(), fft.work_ptr(), reduction.output_ptr()] {
            assert!(!p.is_null());
            assert_eq!(p as usize % 64, 0);
        }
    }
}
