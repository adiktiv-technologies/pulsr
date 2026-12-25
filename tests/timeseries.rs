#![cfg(feature = "timeseries")]
#[path = "../examples/common/mod.rs"]
mod common;
#[path = "../examples/common/window_projection.rs"]
mod window_projection;
use common::DynamicBandStage;
use pulsr::{BackpressurePolicy::*, *};
use window_projection::WindowProjection;

#[test]
fn projection() {
    for dim in [64, 128, 256] {
        let mut calls = 0;
        let mut p = channel_soa::<f32>(256, 1024)
            .window(512, 256)
            .stage(WindowProjection(DynamicBandStage::new(dim)))
            .sink(FnSink(|v: &[f32]| {
                assert_eq!(v.len(), dim);
                assert_eq!(v, &vec![512. / dim as f32; dim]);
                calls += 1;
                Ok(())
            }))
            .build()
            .unwrap();
        p.push(SoaSlice {
            meta: BatchMeta::single(0, 0, 0),
            values: &[1.; 1024],
            timestamps: &[0; 1024],
        })
        .unwrap();
        assert_eq!(calls, 3);
    }
}
#[test]
fn soa_lengths() {
    let mut p = channel_soa::<f32>(256, 1024)
        .window(512, 256)
        .sink(FnSink(|_: WindowedSlice<'_, f32>| Ok(())))
        .build()
        .unwrap();
    for (n, t, expected, actual) in [(0, 0, 256, 0), (3, 3, 256, 3), (512, 256, 512, 256)] {
        assert_eq!(
            p.push(SoaSlice {
                meta: BatchMeta::single(0, 0, 0),
                timestamps: &vec![0; t],
                values: &vec![1.; n]
            }),
            Err(PulseError::InvalidBatchLength { expected, actual })
        );
    }
    assert!(matches!(
        LocalSoaBipBuffer::<()>::allocate(1, 4, SkipOldest),
        Err(AllocError::InvalidCapacity { .. })
    ));
    assert!(matches!(
        LocalSoaBipBuffer::<u8>::allocate(1, 1 << (usize::BITS - 3), SkipOldest),
        Err(AllocError::InvalidCapacity { .. })
    ));
}
fn time(i: usize) -> u64 {
    (i * i + 7) as u64
}
#[test]
fn exact_times() {
    for (b, n, h) in [
        (256, 1024, 512),
        (512, 256, 128),
        (256, 512, 512),
        (4, 8, 1),
    ] {
        let builder = channel_soa::<f32>(b, 1024).window(n, h);
        let mut buf = builder.allocate_local_soa_buffer(RejectNewest).unwrap();
        let mut count = 0;
        let mut p = builder
            .sink(FnSink(|w: WindowedSlice<'_, f32>| {
                let first = count * h;
                let last = first + n - 1;
                assert_eq!(
                    w.meta,
                    BatchMeta {
                        id_start: (first / b) as u64,
                        id_end: (last / b) as u64,
                        t_start: time(first),
                        t_end: time(last)
                    }
                );
                assert!(w
                    .values
                    .iter()
                    .copied()
                    .eq((first..=last).map(|i| i as f32)));
                count += 1;
                Ok(())
            }))
            .build()
            .unwrap();
        for start in (0..2048).step_by(b) {
            let range = start..start + b;
            buf.push_soa_batch(
                &range.clone().map(time).collect::<Vec<_>>(),
                &range.map(|i| i as f32).collect::<Vec<_>>(),
            )
            .unwrap();
            if start == 0 || buf.len() == 1024 || start + b == 2048 {
                buf.drain_into(&mut p).unwrap();
            }
        }
        assert_eq!(count, (2048 - n) / h + 1);
    }
}
#[test]
fn lockstep() {
    for policy in [RejectNewest, SkipOldest] {
        let mut b = LocalSoaBipBuffer::<f32>::allocate(2, 8, policy).unwrap();
        let vp = b.values_ptr();
        let tp = b.timestamps_ptr();
        assert_eq!((b.batch_size(), b.capacity()), (2, 8));
        if cfg!(feature = "simd") {
            assert_eq!(vp as usize % 64, 0);
            assert_eq!(tp as usize % 64, 0);
        }
        for i in 0..4 {
            let t = 2 * i;
            assert_eq!(
                b.push_soa_batch(&[t, t + 1], &[t as f32, (t + 1) as f32]),
                Ok(BatchMeta::single(i, t, t + 1))
            );
        }
        for (ts, vs) in [(&[1][..], &[1., 2.][..]), (&[1, 2][..], &[1.][..])] {
            assert_eq!(
                b.push_soa_batch(ts, vs),
                Err(PulseError::InvalidBatchLength {
                    expected: 2,
                    actual: 1
                })
            );
        }
        assert!(b.consume(1).is_err());
        assert_eq!(b.front().unwrap().timestamps, &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(b.skipped_batches(), 0);
        if policy == RejectNewest {
            assert_eq!(b.push_soa_batch(&[8, 9], &[8., 9.]), Err(PulseError::Full));
            b.consume(2).unwrap();
        }
        assert_eq!(
            b.push_soa_batch(&[8, 9], &[8., 9.]),
            Ok(BatchMeta::single(4, 8, 9))
        );
        assert_eq!(b.skipped_batches(), usize::from(policy == SkipOldest));
        let (a, z) = b.regions();
        assert_eq!(a.unwrap().values.as_ptr(), vp.wrapping_add(2));
        assert_eq!(a.unwrap().timestamps.as_ptr(), tp.wrapping_add(2));
        assert_eq!(z.unwrap().values.as_ptr(), vp);
        assert_eq!(z.unwrap().timestamps.as_ptr(), tp);
        let mut calls = 0;
        let mut sink = FnSink(|s: SoaSlice<'_, f32>| {
            let (start, end) = if calls == 0 { (2, 7) } else { (8, 9) };
            assert_eq!(
                s.meta,
                BatchMeta {
                    id_start: start / 2,
                    id_end: end / 2,
                    t_start: start,
                    t_end: end
                }
            );
            assert!(s.timestamps.iter().copied().eq(start..=end));
            assert!(s.values.iter().copied().eq((start..=end).map(|t| t as f32)));
            calls += 1;
            if calls == 2 {
                Err(PulseError::Disconnected)
            } else {
                Ok(())
            }
        });
        assert_eq!(b.drain_into(&mut sink), Err(PulseError::Disconnected));
        assert_eq!(b.len(), 2);
        assert_eq!(b.drain_into(&mut sink), Ok(2));
        assert_eq!(calls, 3);
        assert!(b.is_empty());
    }
}
