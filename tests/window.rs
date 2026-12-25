use pulsr::*;

fn rejection(n: usize, h: usize) -> Option<AllocError> {
    channel::<f32>(256, 256)
        .window(n, h)
        .sink(FnSink(|_: &[f32]| Ok(())))
        .build()
        .err()
}
#[test]
fn geometry() {
    for value in [0, 300, 500] {
        assert_eq!(
            rejection(value, 1),
            Some(AllocError::NotPowerOfTwo {
                field: "window_size",
                value
            })
        );
        assert_eq!(
            rejection(512, value),
            Some(AllocError::NotPowerOfTwo {
                field: "window_hop",
                value
            })
        );
        assert_eq!(
            WindowStage::<u8>::new(8, 4).allocate(value),
            Err(AllocError::NotPowerOfTwo {
                field: "batch_size",
                value
            })
        );
    }
    assert_eq!(
        rejection(256, 512),
        Some(AllocError::InvalidWindow {
            size: 256,
            hop: 512
        })
    );
    let e = channel::<u8>(256, 512)
        .window(1024, 512)
        .stage(PassThrough)
        .sink(FnSink(|_: &[u8]| Ok(())))
        .build()
        .err();
    assert_eq!(
        e,
        Some(AllocError::InvalidCapacity {
            requested: 512,
            min_required: 1024
        })
    );
    assert!(matches!(
        WindowStage::<()>::new(8, 4).allocate(4),
        Err(AllocError::InvalidCapacity { .. })
    ));
    assert!(matches!(
        WindowStage::<u8>::new(1 << (usize::BITS - 1), 1).allocate(1),
        Err(AllocError::InvalidCapacity { .. })
    ));
}
#[test]
fn split_and_hop() {
    for (b, n, h) in [
        (256, 1024, 512),
        (512, 256, 128),
        (256, 512, 512),
        (1, 1, 1),
        (4, 8, 1),
        (8, 2, 2),
    ] {
        let mut ids = vec![];
        let mut p = channel_tracked::<usize>(b, 1024)
            .window(n, h)
            .sink(FnSink(|w: WindowedSlice<'_, usize>| {
                let start = ids.len() * h;
                assert_eq!(w.values.len(), n);
                assert!(w.values.iter().copied().eq(start..start + n));
                assert_eq!(w.meta.id_start, (start / b) as u64);
                assert_eq!(w.meta.id_end, ((start + n - 1) / b) as u64);
                ids.push((w.meta.id_start, w.meta.id_end));
                if cfg!(feature = "simd") {
                    assert_eq!(w.values.as_ptr() as usize % 64, 0);
                }
                Ok(())
            }))
            .build()
            .unwrap();
        let mut buf = LocalBipBuffer::allocate(b, 1024, BackpressurePolicy::RejectNewest).unwrap();
        let ramp: Vec<_> = (0..2048).collect();
        for (i, chunk) in ramp.chunks_exact(b).enumerate() {
            buf.push_batch(chunk, i as u64, i as u64).unwrap();
            if i == 0 || buf.len() == 1024 || (i + 1) * b == 2048 {
                if buf.len() == 1024 {
                    assert_eq!(buf.regions().1.len(), b);
                }
                let len = buf.len();
                assert_eq!(buf.drain_tracked_into(&mut p), Ok(len));
            }
        }
        assert_eq!(buf.skipped_batches(), 0);
        assert_eq!(ids.len(), (2048 - n) / h + 1);
        if n == 1024 {
            assert_eq!(ids, [(0, 3), (2, 5), (4, 7)]);
        }
    }
}
#[test]
fn tracked_wrap() {
    let mut buf = LocalBipBuffer::allocate(256, 1024, BackpressurePolicy::SkipOldest).unwrap();
    for id in 0..5 {
        buf.push_batch(&[id; 256], id, id).unwrap();
    }
    let mut count = 0;
    let mut p = channel_tracked::<u64>(256, 1024)
        .window(1024, 512)
        .sink(FnSink(|w: WindowedSlice<'_, u64>| {
            assert_eq!(
                w.meta,
                BatchMeta {
                    id_start: 1,
                    id_end: 4,
                    t_start: 1,
                    t_end: 4
                }
            );
            for (i, block) in w.values.chunks_exact(256).enumerate() {
                assert_eq!(block, &[i as u64 + 1; 256]);
            }
            count += 1;
            Ok(())
        }))
        .build()
        .unwrap();
    assert_eq!(buf.drain_tracked_into(&mut p), Ok(1024));
    assert_eq!(count, 1);
}
#[test]
fn bypass_and_error() {
    let mut stage = Bypassable::new(WindowStage::new(4, 2));
    assert_eq!(stage.mode(), StageMode::Active);
    stage.inner_mut().allocate(2).unwrap();
    assert_eq!((stage.inner().size(), stage.inner().hop()), (4, 2));
    let mut out = vec![];
    let mut collect = |x: &[i32]| {
        out.push(x.to_vec());
        Ok(())
    };
    <_ as Stage<SliceFamily<i32>>>::process(&mut stage, &[1, 2], &mut collect).unwrap();
    stage.set_mode(StageMode::Bypass);
    <_ as Stage<SliceFamily<i32>>>::process(&mut stage, &[9, 9], &mut collect).unwrap();
    assert_eq!(stage.inner().buffered(), 2);
    stage.set_mode(StageMode::Active);
    <_ as Stage<SliceFamily<i32>>>::process(&mut stage, &[3, 4], &mut collect).unwrap();
    assert_eq!(out, [vec![9, 9], vec![1, 2, 3, 4]]);
    assert_eq!(
        <_ as Stage<SliceFamily<i32>>>::process(&mut stage, &[5, 6, 7, 8], &mut |_| Err(
            PulseError::Disconnected
        )),
        Err(PulseError::Disconnected)
    );
    assert_eq!(stage.inner().buffered(), 2);
    <_ as Stage<SliceFamily<i32>>>::process(&mut stage, &[9, 10], &mut |x| {
        assert_eq!(x, [5, 6, 9, 10]);
        Ok(())
    })
    .unwrap();
    stage.inner_mut().reset();
    assert_eq!(stage.inner().buffered(), 0);
}
#[test]
fn ambiguous_ids() {
    for (id_start, id_end) in [(0, u64::MAX), (9, 1), (4, 8)] {
        let meta = BatchMeta {
            id_start,
            id_end,
            t_start: 11,
            t_end: 19,
        };
        let mut count = 0;
        let mut p = channel_tracked::<u8>(2, 4)
            .window(2, 2)
            .sink(FnSink(|w: WindowedSlice<'_, u8>| {
                assert_eq!(w.meta, meta);
                count += 1;
                Ok(())
            }))
            .build()
            .unwrap();
        p.push(TrackedSlice {
            values: &[0; 4],
            meta,
        })
        .unwrap();
        assert_eq!(count, 2);
    }
}
