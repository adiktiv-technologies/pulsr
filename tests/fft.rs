#![cfg(feature = "fft")]
use core::f32::consts::TAU;
use pulsr::*;
const N: usize = 512;
const B: usize = 256;

#[test]
fn million_windows() {
    let mut p = channel::<f32>(B, 1024)
        .window(N, B)
        .fft_real(WindowFn::Hann)
        .reduce_spectrum(128, ReductionMode::PowerMean)
        .sink(LatestStateSink::allocate(128).unwrap())
        .build()
        .unwrap();
    let input = [1.; B];
    p.push(&input).unwrap();
    let pointers =
        |fft: &RealFftStage, reduction: &SpectralReductionStage, sink: &LatestStateSink<f32>| {
            [
                fft.weights_ptr(),
                fft.work_ptr(),
                fft.scratch_ptr().cast(),
                fft.spectrum_ptr().cast(),
                reduction.output_ptr(),
                sink.as_ptr(),
            ]
        };
    let initial = pointers(&p.stage().0 .1, &p.stage().1, p.sink());
    assert!(initial.iter().all(|ptr| !ptr.is_null()));
    for _ in 0..1_000_000 {
        p.push(&input).unwrap();
        assert_eq!(pointers(&p.stage().0 .1, &p.stage().1, p.sink()), initial);
    }
    assert_eq!(p.sink().updates(), 1_000_000);
    assert!(p.sink().latest_values().unwrap()[0] > 0.);
}

fn signal(k: f32) -> [f32; N] {
    core::array::from_fn(|i| (TAU * k * i as f32 / N as f32).cos())
}
fn transform(x: &[f32], win: WindowFn) -> Vec<Complex<f32>> {
    let mut result = Vec::new();
    let mut p = channel::<f32>(B, 1024)
        .window(N, B)
        .fft_real(win)
        .sink(FnSink(|v: &[Complex<f32>]| {
            result.extend_from_slice(v);
            Ok(())
        }))
        .build()
        .unwrap();
    p.push(x).unwrap();
    assert_eq!(result.len(), 257);
    result
}
#[test]
fn analytic() {
    let off = signal(32.5);
    let leakage = |win| {
        let bins = transform(&off, win);
        let outside: f32 = bins
            .iter()
            .enumerate()
            .filter(|(i, _)| !(30..=35).contains(i))
            .map(|(_, x)| x.norm_sqr())
            .sum();
        outside / bins.iter().map(Complex::norm_sqr).sum::<f32>()
    };
    let reference = leakage(WindowFn::Rectangular);
    for (win, gain) in [
        (WindowFn::Rectangular, 1.),
        (WindowFn::Hann, 0.5),
        (WindowFn::Hamming, 0.54),
    ] {
        let dc = transform(&[1.; N], win);
        assert!((dc[0].re - N as f32 * gain).abs() < 1e-4);
        let mut x = signal(32.);
        for v in &mut x {
            *v += 1.;
        }
        let bins = transform(&x, win);
        assert!((bins[0].re - 512. * gain).abs() < 1e-3);
        assert!((bins[32].re - 256. * gain).abs() < 1e-3);
        assert!(bins[32].im.abs() < 1e-3);
        if win != WindowFn::Rectangular {
            assert!(leakage(win) < reference * 0.05);
        }
    }
    let mut impulse = [0.; N];
    impulse[0] = 1.;
    assert!(transform(&impulse, WindowFn::Rectangular)
        .iter()
        .all(|z| *z == Complex::new(1., 0.)));
}

#[test]
fn bands() {
    let bins: Vec<_> = (0..257)
        .map(|i| Complex::new((i % 13) as f32, (i % 7) as f32))
        .collect();
    for dim in [64, 128, 256, 97, 1, 257] {
        for mode in [
            ReductionMode::PowerSum,
            ReductionMode::PowerMean,
            ReductionMode::RmsMagnitude,
        ] {
            let mut r = SpectralReductionStage::new(N, dim, mode);
            r.allocate(B).unwrap();
            assert_eq!(
                (r.fft_size(), r.num_bins(), r.target_dim(), r.mode()),
                (N, 257, dim, mode)
            );
            let mut received = false;
            <_ as Stage<SliceFamily<Complex<f32>>>>::process(&mut r, &bins, &mut |out| {
                assert_eq!(out.len(), dim);
                for (i, value) in out.iter().enumerate() {
                    let group = &bins[i * 257 / dim..(i + 1) * 257 / dim];
                    let sum: f32 = group.iter().map(Complex::norm_sqr).sum();
                    let mean = sum / group.len() as f32;
                    let expected = match mode {
                        ReductionMode::PowerSum => sum,
                        ReductionMode::PowerMean => mean,
                        ReductionMode::RmsMagnitude => mean.sqrt(),
                    };
                    assert!((value - expected).abs() <= 1e-5);
                }
                received = true;
                Ok(())
            })
            .unwrap();
            assert!(received);
        }
    }
}

#[test]
fn errors_and_bypass() {
    for (size, e) in [
        (
            0,
            AllocError::NotPowerOfTwo {
                field: "fft_size",
                value: 0,
            },
        ),
        (
            500,
            AllocError::NotPowerOfTwo {
                field: "fft_size",
                value: 500,
            },
        ),
        (
            1,
            AllocError::InvalidCapacity {
                requested: 1,
                min_required: 2,
            },
        ),
    ] {
        assert_eq!(RealFftStage::new(size, WindowFn::Hann).allocate(B), Err(e));
        assert_eq!(
            SpectralReductionStage::new(size, 1, ReductionMode::PowerMean).allocate(B),
            Err(e)
        );
    }
    for (dim, requested, min_required) in [(0, 0, 1), (300, 257, 300)] {
        assert_eq!(
            SpectralReductionStage::new(N, dim, ReductionMode::PowerMean).allocate(B),
            Err(AllocError::InvalidCapacity {
                requested,
                min_required
            })
        );
    }
    let mut r = SpectralReductionStage::new(N, 1, ReductionMode::PowerSum);
    r.allocate(B).unwrap();
    assert_eq!(
        <_ as Stage<SliceFamily<Complex<f32>>>>::process(&mut r, &[], &mut |_| Ok(())),
        Err(PulseError::DspLengthMismatch)
    );
    let mut p = channel::<f32>(2, 4)
        .fft_real(WindowFn::Rectangular)
        .sink(FnSink(|bins: &[Complex<f32>]| {
            assert_eq!(bins, &[Complex::new(3., 0.), Complex::new(-1., 0.)]);
            Err(PulseError::Disconnected)
        }))
        .build()
        .unwrap();
    assert_eq!(p.push(&[0.; 4]), Err(PulseError::DspLengthMismatch));
    p.stage_mut().1.set_mode(StageMode::Bypass);
    p.push(&[1., 2.]).unwrap();
    p.stage_mut().1.set_mode(StageMode::Active);
    assert_eq!(p.push(&[1., 2.]), Err(PulseError::Disconnected));
}

#[test]
fn tracked() {
    let meta = BatchMeta::single(7, 100, 611);
    let input = TrackedSlice {
        meta,
        values: &[1.; N],
    };
    let mut p = channel_tracked::<f32>(N, N)
        .fft_real(WindowFn::Rectangular)
        .reduce_spectrum(1, ReductionMode::PowerSum)
        .sink(LatestStateSink::allocate(1).unwrap())
        .build()
        .unwrap();
    p.push(input).unwrap();
    assert_eq!(
        p.sink().latest(),
        Some(TrackedSlice {
            meta,
            values: &[262144.]
        })
    );
    let mut calls = 0;
    let mut direct = channel_tracked::<f32>(N, N)
        .window(N, B)
        .fft_real(WindowFn::Hann)
        .sink(FnSink(|s: WindowedSpectrum<'_, f32>| {
            assert_eq!(s.meta, meta);
            calls += 1;
            Ok(())
        }))
        .build()
        .unwrap();
    direct.push(input).unwrap();
    assert_eq!(calls, 1);
}

#[cfg(feature = "timeseries")]
#[test]
fn overlap_wrap() {
    let samples: Vec<_> = (0..B * 10)
        .map(|i| ((i * 37 % 137) as f32 - 68.) / 32.)
        .collect();
    let times: Vec<_> = (0..samples.len()).map(|i| (i * i + 19) as u64).collect();
    let builder = channel_soa::<f32>(B, 1024)
        .window(N, B)
        .fft_real(WindowFn::Hann);
    let mut buffer = builder
        .allocate_local_soa_buffer(BackpressurePolicy::RejectNewest)
        .unwrap();
    let mut count = 0;
    let mut independent = realfft::RealFftPlanner::<f32>::new();
    let plan = independent.plan_fft_forward(N);
    let mut p = builder
        .sink(FnSink(|s: WindowedSpectrum<'_, f32>| {
            let start = count * B;
            let mut input: Vec<_> = samples[start..start + N]
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    let phase = i as f64 / N as f64;
                    x * (0.5 * (1. - (phase * core::f64::consts::TAU).cos())) as f32
                })
                .collect();
            let mut expected = plan.make_output_vec();
            plan.process(&mut input, &mut expected).unwrap();
            assert_eq!(s.bins, expected);
            assert_eq!(
                s.meta,
                BatchMeta {
                    id_start: count as u64,
                    id_end: count as u64 + 1,
                    t_start: times[start],
                    t_end: times[start + N - 1]
                }
            );
            count += 1;
            Ok(())
        }))
        .build()
        .unwrap();
    for i in 0..10 {
        let r = i * B..(i + 1) * B;
        buffer
            .push_soa_batch(&times[r.clone()], &samples[r])
            .unwrap();
        if i == 0 || buffer.len() == 1024 || i == 9 {
            if buffer.len() == 1024 {
                assert!(buffer.regions().1.is_some());
            }
            buffer.drain_into(&mut p).unwrap();
        }
    }
    assert_eq!(count, 9);
}
