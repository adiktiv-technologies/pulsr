#[path = "../examples/common/mod.rs"]
mod common;
use common::DynamicBandStage;
use pulsr::{BackpressurePolicy::*, *};

#[test]
fn geometry() {
    for n in [0, 300, 500] {
        for (b, c, field) in [(n, 1024, "batch_size"), (1, n, "capacity")] {
            let err = AllocError::NotPowerOfTwo { field, value: n };
            assert_eq!(
                channel::<u8>(b, c)
                    .sink(FnSink(|_: &[u8]| Ok(())))
                    .build()
                    .err(),
                Some(err)
            );
            assert_eq!(
                LocalBipBuffer::<u8>::allocate(b, c, RejectNewest).err(),
                Some(err)
            );
        }
    }
    assert_eq!(
        channel_tracked::<u8>(8, 4)
            .sink(FnSink(|_: TrackedSlice<'_, u8>| Ok(())))
            .build()
            .err(),
        Some(AllocError::InvalidCapacity {
            requested: 4,
            min_required: 8
        })
    );
    let b = channel::<u8>(4, 8);
    assert_eq!((b.batch_size(), b.capacity()), (4, 8));
    let mut p = b.sink(FnSink(|_: &[u8]| Ok(()))).build().unwrap();
    assert_eq!((p.batch_size(), p.capacity()), (4, 8));
    for actual in [0, 3, 5] {
        assert_eq!(
            p.push(&[0; 8][..actual]),
            Err(PulseError::InvalidBatchLength {
                expected: 4,
                actual
            })
        );
    }
    p.push(&[0; 8]).unwrap();
}
#[test]
fn refusals() {
    assert!(matches!(
        LocalBipBuffer::<()>::allocate(1, 1, RejectNewest),
        Err(AllocError::InvalidCapacity { .. })
    ));
    assert!(matches!(
        LocalBipBuffer::<u8>::allocate(1, 1 << (usize::BITS - 2), RejectNewest),
        Err(AllocError::InvalidCapacity { .. })
    ));
    let mut b = LocalBipBuffer::allocate(2, 2, RejectNewest).unwrap();
    assert!(matches!(
        b.push_batch(&[1], 0, 0),
        Err(PulseError::InvalidBatchLength { .. })
    ));
    b.push_batch(&[1, 2], 0, 1).unwrap();
    assert_eq!(b.push_batch(&[3, 4], 2, 3), Err(PulseError::Full));
    assert!(b.consume(1).is_err());
    assert!(b.consume(4).is_err());
    assert_eq!(b.regions().0, &[1, 2]);
    b.consume(2).unwrap();
    assert_eq!(b.push_batch(&[3, 4], 2, 3).unwrap().id_start, 1);
    let mut p = channel_tracked::<u8>(2, 2)
        .sink(FnSink(|_: TrackedSlice<'_, u8>| Ok(())))
        .build()
        .unwrap();
    assert_eq!(
        p.push(TrackedSlice {
            meta: BatchMeta::single(0, 0, 0),
            values: &[]
        }),
        Err(PulseError::InvalidBatchLength {
            expected: 2,
            actual: 0
        })
    );
}
#[test]
fn wrap_and_retry() {
    let builder = channel_tracked::<f32>(256, 1024);
    let mut b = builder.allocate_local_buffer(SkipOldest).unwrap();
    let base = b.as_ptr() as usize;
    let align = if cfg!(feature = "simd") {
        64
    } else {
        std::mem::align_of::<f32>()
    };
    assert_eq!(base % align, 0);
    for i in 0..6 {
        if i == 4 {
            b.consume(256).unwrap();
        }
        assert_eq!(
            b.push_batch(&[i as f32; 256], 10 * i, 10 * i + 7).unwrap(),
            BatchMeta::single(i, i * 10, i * 10 + 7)
        );
    }
    assert_eq!(b.skipped_batches(), 1);
    assert_eq!(b.regions().1.len(), 512);
    let mut calls = 0;
    let mut p = builder
        .sink(FnSink(|item: TrackedSlice<'_, f32>| {
            let ptr = item.values.as_ptr() as usize;
            assert_eq!(ptr % align, 0);
            assert!(ptr >= base && ptr + std::mem::size_of_val(item.values) <= base + 4096);
            let id = if calls == 0 { 2 } else { 4 };
            assert_eq!(ptr, base + (id as usize % 4) * 1024);
            assert_eq!(item.values.len(), 512);
            assert_eq!(
                item.meta,
                BatchMeta {
                    id_start: id,
                    id_end: id + 1,
                    t_start: id * 10,
                    t_end: id * 10 + 17
                }
            );
            for (j, chunk) in item.values.chunks_exact(256).enumerate() {
                assert_eq!(chunk, &[(id as usize + j) as f32; 256]);
            }
            calls += 1;
            if calls == 2 {
                Err(PulseError::Disconnected)
            } else {
                Ok(())
            }
        }))
        .build()
        .unwrap();
    assert_eq!(b.drain_tracked_into(&mut p), Err(PulseError::Disconnected));
    assert_eq!(b.len(), 512);
    assert!(b.regions().1.is_empty());
    assert_eq!(b.drain_tracked_into(&mut p), Ok(512));
    assert!(b.is_empty());
    assert_eq!(calls, 3);
    for i in 6..18 {
        b.push_batch(&[i as f32; 256], i, i).unwrap();
    }
    assert_eq!(b.skipped_batches(), 9);
    assert_eq!(b.front().unwrap().meta.id_start, 14);
}
#[test]
fn dynamic_chain() {
    for dim in [64, 128, 256, 97] {
        let mut count = 0;
        let mut p = channel::<f32>(256, 1024)
            .stage(DynamicBandStage::new(256))
            .stage(DynamicBandStage::new(dim))
            .sink(FnSink(|out: &[f32]| {
                assert_eq!(out.len(), dim);
                assert_eq!(out.iter().sum::<f32>(), 256.);
                count += 1;
                Ok(())
            }))
            .build()
            .unwrap();
        for _ in 0..2 {
            p.push(&[1.; 256]).unwrap();
        }
        assert_eq!(count, 2);
    }
}

#[test]
fn projection_limits() {
    for dim in [0, usize::MAX] {
        let result = channel::<f32>(4, 8)
            .stage(DynamicBandStage::new(dim))
            .sink(FnSink(|_: &[f32]| Ok(())))
            .build();
        assert!(matches!(result, Err(AllocError::InvalidCapacity { .. })));
    }
}

#[test]
fn fifo_model() {
    use std::collections::VecDeque;
    for policy in [RejectNewest, SkipOldest] {
        for capacity in [2, 4, 8, 16, 32] {
            let mut buffer = LocalBipBuffer::allocate(2, capacity, policy).unwrap();
            let mut expected = VecDeque::new();
            let mut next = 0;
            for tick in 0..512 {
                if tick % 7 == 6 {
                    let n = (tick % 5).min(expected.len());
                    buffer.consume(n * 2).unwrap();
                    expected.drain(..n);
                } else {
                    let result = buffer.push_batch(&[tick, tick], tick as u64, tick as u64);
                    if expected.len() == capacity / 2 {
                        if policy == RejectNewest {
                            assert_eq!(result, Err(PulseError::Full));
                            continue;
                        }
                        expected.pop_front();
                    }
                    assert_eq!(result.unwrap().id_start, next);
                    expected.push_back((next, tick));
                    next += 1;
                }
                let (a, b) = buffer.regions();
                assert!(a
                    .iter()
                    .chain(b)
                    .copied()
                    .eq(expected.iter().flat_map(|&(_, v)| [v, v])));
                if let Some(frame) = buffer.front() {
                    let (start, t0) = expected[0];
                    let (end, t1) = expected[a.len() / 2 - 1];
                    assert_eq!(
                        frame.meta,
                        BatchMeta {
                            id_start: start,
                            id_end: end,
                            t_start: t0 as u64,
                            t_end: t1 as u64
                        }
                    );
                } else {
                    assert!(expected.is_empty());
                }
            }
        }
    }
}
