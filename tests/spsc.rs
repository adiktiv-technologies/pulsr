#![cfg(feature = "spsc")]
use pulsr::{BackpressurePolicy::*, PulseError::*, *};
use std::thread;

#[test]
fn contracts() {
    fn assert_send<T: Send>() {}
    assert_send::<SpscProducer<f32>>();
    assert_send::<SpscConsumer<f32>>();
    #[cfg(feature = "timeseries")]
    {
        assert_send::<SpscSoaProducer<f32>>();
        assert_send::<SpscSoaConsumer<f32>>();
    }
    for (b, c) in [(0, 1), (3, 8), (4, 0), (2, 6)] {
        assert!(matches!(
            spsc_channel::<u8>(b, c, SkipOldest),
            Err(AllocError::NotPowerOfTwo { .. })
        ));
    }
    for (b, c) in [
        (8, 4),
        (1, 1 << (usize::BITS - 1)),
        (1, 1 << (usize::BITS - 2)),
    ] {
        assert!(matches!(
            spsc_channel::<u8>(b, c, SkipOldest),
            Err(AllocError::InvalidCapacity { .. })
        ));
    }
    assert!(matches!(
        spsc_channel::<()>(1, 1, RejectNewest),
        Err(AllocError::InvalidCapacity { .. })
    ));
    let builder = channel_tracked::<u8>(2, 4);
    let (mut tx, mut rx) = builder.allocate_spsc_channel(RejectNewest).unwrap();
    assert_eq!(
        (
            rx.batch_size(),
            rx.capacity(),
            tx.batch_size(),
            tx.capacity()
        ),
        (2, 4, 2, 4)
    );
    let mut sink = FnSink(|_: &[u8]| Ok(()));
    assert_eq!(rx.drain_into(&mut sink), Ok(0));
    assert_eq!(
        tx.push_batch(&[0], 0, 0),
        Err(InvalidBatchLength {
            expected: 2,
            actual: 1
        })
    );
    assert!(tx.is_empty());
    assert_eq!(tx.push_batch(&[1, 2], 1, 2), Ok(BatchMeta::single(0, 1, 2)));
    tx.push_batch(&[3, 4], 3, 4).unwrap();
    assert_eq!(tx.push_batch(&[5, 6], 5, 6), Err(Full));
    assert_eq!(rx.len(), 4);
    drop(tx);
    assert!(rx.is_disconnected());
    let mut pipe = builder
        .sink(LatestStateSink::allocate(4).unwrap())
        .build()
        .unwrap();
    assert_eq!(rx.drain_tracked_into(&mut pipe), Ok(4));
    assert_eq!(pipe.sink().latest_values(), Some(&[1, 2, 3, 4][..]));
    assert_eq!(rx.drain_into(&mut sink), Err(Disconnected));
    let (mut tx, rx) = pipe.allocate_spsc_channel(SkipOldest).unwrap();
    thread::scope(|scope| {
        let writer = scope.spawn(move || {
            loop {
                match tx.push_batch(&[1, 2], 0, 0) {
                    Ok(_) => thread::yield_now(),
                    Err(Disconnected) => break,
                    other => panic!("{other:?}"),
                }
            }
            assert!(tx.is_disconnected());
            assert_eq!(tx.push_batch(&[], 0, 0), Err(Disconnected));
        });
        while rx.is_empty() {
            thread::yield_now();
        }
        drop(rx);
        writer.join().unwrap();
    });
}

#[test]
fn fifo_wrap() {
    let (mut tx, mut rx) = spsc_channel::<usize>(64, 256, RejectNewest).unwrap();
    let base = rx.as_ptr();
    assert_eq!(base, rx.values_ptr());
    let mut id = 0;
    for round in 0..512 {
        for i in 0..3 {
            let batch = 3 * round + i;
            tx.push_batch(&[batch; 64], batch as u64, batch as u64)
                .unwrap();
        }
        let mut calls = 0;
        assert_eq!(
            rx.drain_tracked_into(&mut FnSink(|x: TrackedSlice<'_, usize>| {
                calls += 1;
                assert_eq!(x.values.as_ptr(), base.wrapping_add(id % 8 * 64));
                if cfg!(feature = "simd") {
                    assert_eq!(x.values.as_ptr() as usize % 64, 0);
                }
                assert_eq!(x.meta.id_start, id as u64);
                for block in x.values.chunks_exact(64) {
                    assert_eq!(block, &[id; 64]);
                    id += 1;
                }
                assert_eq!(x.meta.id_end, id as u64 - 1);
                Ok(())
            })),
            Ok(192)
        );
        assert!((1..=2).contains(&calls));
    }
    assert_eq!(id, 1536);
}

#[test]
fn pinned_collision_error_and_unwind() {
    for panic in [false, true] {
        let (mut tx, mut rx) = spsc_channel::<usize>(1, 2, SkipOldest).unwrap();
        tx.push_batch(&[0], 0, 0).unwrap();
        tx.push_batch(&[1], 1, 1).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            rx.drain_into(&mut FnSink(|loan: &[usize]| {
                assert_eq!(loan, [0, 1]);
                tx.push_batch(&[2], 2, 2).unwrap();
                tx.push_batch(&[3], 3, 3).unwrap();
                assert_eq!(tx.push_batch(&[4], 4, 4), Err(Full));
                assert_eq!(tx.skipped_batches(), 0);
                assert_eq!(loan, [0, 1]);
                if panic {
                    panic!("abort sink")
                }
                Err(Disconnected)
            }))
        }));
        if panic {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap(), Err(Disconnected));
        }
        assert_eq!(tx.push_batch(&[4], 4, 4), Ok(BatchMeta::single(4, 4, 4)));
        assert_eq!(rx.skipped_batches(), 1);
        let mut seen = vec![];
        assert_eq!(
            rx.drain_into(&mut FnSink(|x: &[usize]| {
                seen.extend_from_slice(x);
                Ok(())
            })),
            Ok(2)
        );
        assert_eq!(seen, [3, 4]);
    }
}

#[cfg(feature = "timeseries")]
#[test]
fn soa_atomic() {
    let (mut tx, mut rx) = channel_soa::<i32>(2, 4)
        .allocate_spsc_soa_channel(SkipOldest)
        .unwrap();
    tx.push_soa_batch(&[1, 2], &[1, 2]).unwrap();
    tx.push_soa_batch(&[3, 4], &[3, 4]).unwrap();
    for (ts, x) in [(&[0][..], &[1, 2][..]), (&[1, 2][..], &[0][..])] {
        assert_eq!(
            tx.push_soa_batch(ts, x),
            Err(InvalidBatchLength {
                expected: 2,
                actual: 1
            })
        );
    }
    assert_eq!(tx.skipped_batches(), 0);
    assert_eq!(
        rx.drain_into(&mut FnSink(|x: SoaSlice<'_, i32>| {
            assert_eq!(x.timestamps, [1, 2, 3, 4]);
            assert_eq!(x.values, [1, 2, 3, 4]);
            Err(DspLengthMismatch)
        })),
        Err(DspLengthMismatch)
    );
    assert!(rx.is_empty());
    drop(rx);
    assert_eq!(tx.push_soa_batch(&[], &[]), Err(Disconnected));
}

#[cfg(feature = "timeseries")]
#[test]
fn lossless() {
    const B: usize = 64;
    let (mut tx, mut rx) = spsc_soa_channel::<u64>(B, 512, RejectNewest).unwrap();
    thread::scope(|scope| {
        let writer = scope.spawn(move || {
            for id in 0..65536 {
                let ts = core::array::from_fn::<_, B, _>(|i| id * 64 + i as u64);
                let values = ts.map(|t| t ^ 123);
                loop {
                    match tx.push_soa_batch(&ts, &values) {
                        Ok(m) => {
                            assert_eq!(m.id_start, id);
                            break;
                        }
                        Err(Full) => thread::yield_now(),
                        err => panic!("{err:?}"),
                    }
                }
            }
        });
        let vp = rx.values_ptr();
        let tp = rx.timestamps_ptr();
        let mut next = 0;
        loop {
            let result = rx.drain_into(&mut FnSink(|f: SoaSlice<'_, u64>| {
                let offset = next as usize % 1024;
                assert_eq!(f.values.as_ptr(), vp.wrapping_add(offset));
                assert_eq!(f.timestamps.as_ptr(), tp.wrapping_add(offset));
                if cfg!(feature = "simd") {
                    assert_eq!(f.values.as_ptr() as usize % 64, 0);
                    assert_eq!(f.timestamps.as_ptr() as usize % 64, 0);
                }
                assert_eq!(f.meta.id_start, next / 64);
                assert_eq!(f.meta.t_start, next);
                assert_eq!(f.timestamps.len(), f.values.len());
                for (&t, &x) in f.timestamps.iter().zip(f.values) {
                    assert_eq!((t, x), (next, next ^ 123));
                    next += 1;
                }
                assert_eq!(f.meta.t_end, next - 1);
                assert_eq!(f.meta.id_end, next / 64 - 1);
                Ok(())
            }));
            match result {
                Ok(0) => thread::yield_now(),
                Ok(_) => {}
                Err(Disconnected) => break,
                e => panic!("{e:?}"),
            }
        }
        writer.join().unwrap();
        assert_eq!(next, 65536 * 64);
        assert_eq!(rx.skipped_batches(), 0);
    });
}

#[cfg(feature = "timeseries")]
#[test]
fn skip_stress() {
    const TOTAL: usize = 100_000;
    let (mut tx, mut rx) = spsc_soa_channel::<f32>(256, 1024, SkipOldest).unwrap();
    #[cfg(feature = "fft")]
    let mut pipe = channel_soa::<f32>(256, 1024)
        .window(512, 256)
        .fft_real(WindowFn::Hann)
        .reduce_spectrum(97, ReductionMode::PowerMean)
        .sink(LatestStateSink::allocate(97).unwrap())
        .build()
        .unwrap();
    thread::scope(|scope| {
        let writer = scope.spawn(move || {
            let mut full = 0;
            for id in 0..TOTAL {
                let seq = id as u64;
                loop {
                    match tx.push_soa_batch(&[seq; 256], &[seq as f32 + 0.5; 256]) {
                        Ok(meta) => {
                            assert_eq!(meta, BatchMeta::single(seq, seq, seq));
                            break;
                        }
                        Err(Full) => {
                            full += 1;
                            thread::yield_now();
                        }
                        e => panic!("{e:?}"),
                    }
                }
            }
            full
        });
        // Ensure that at least one eviction occurs even on a single-core runner.
        while rx.skipped_batches() == 0 {
            thread::yield_now();
        }
        let mut consumed = 0;
        let mut last = None;
        loop {
            match rx.drain_into(&mut FnSink(|f: SoaSlice<'_, f32>| {
                if consumed % 17 == 0 {
                    thread::yield_now();
                }
                let m = f.meta;
                assert!(last.map_or(true, |end| m.id_start > end));
                assert_eq!((m.t_start, m.t_end), (m.id_start, m.id_end));
                assert_eq!(f.timestamps.len(), f.values.len());
                assert_eq!(f.values.len(), (m.id_end - m.id_start + 1) as usize * 256);
                for (i, (&t, &x)) in f.timestamps.iter().zip(f.values).enumerate() {
                    assert_eq!(t, m.id_start + (i / 256) as u64);
                    assert_eq!(x, t as f32 + 0.5);
                }
                last = Some(m.id_end);
                consumed += f.values.len() / 256;
                #[cfg(feature = "fft")]
                {
                    pipe.push(f)?;
                    if let Some(state) = pipe.sink().latest() {
                        assert_eq!(state.meta.id_end, m.id_end);
                        assert_eq!(state.values.len(), 97);
                        assert!(state.values.iter().all(|x| x.is_finite()));
                    }
                }
                Ok(())
            })) {
                Ok(0) => thread::yield_now(),
                Ok(_) => {}
                Err(Disconnected) => break,
                e => panic!("{e:?}"),
            }
        }
        let full = writer.join().unwrap();
        assert_eq!(last, Some(TOTAL as u64 - 1));
        assert_eq!(consumed + rx.skipped_batches(), TOTAL);
        #[cfg(feature = "fft")]
        assert_eq!(pipe.sink().updates(), consumed as u64 - 1);
        eprintln!(
            "consumed={consumed} skipped={} retried_full={full}",
            rx.skipped_batches()
        );
    });
}

#[test]
fn scalar_threaded_single_slot() {
    let (mut tx, mut rx) = spsc_channel::<u32>(4, 4, RejectNewest).unwrap();
    thread::scope(|scope| {
        scope.spawn(move || {
            for i in 0..4096 {
                loop {
                    match tx.push_batch(&[i; 4], i.into(), i.into()) {
                        Ok(m) => {
                            assert_eq!(m.id_start, i as u64);
                            break;
                        }
                        Err(Full) => thread::yield_now(),
                        e => panic!("{e:?}"),
                    }
                }
            }
        });
        let mut expected = 0;
        loop {
            match rx.drain_into(&mut FnSink(|v: &[u32]| {
                assert_eq!(v, [expected; 4]);
                expected += 1;
                Ok(())
            })) {
                Ok(0) => thread::yield_now(),
                Ok(4) => {}
                Err(Disconnected) => break,
                e => panic!("{e:?}"),
            }
        }
        assert_eq!(expected, 4096);
    });
}

#[test]
fn error_discards_both_regions() {
    let (mut tx, mut rx) = spsc_channel(1, 2, SkipOldest).unwrap();
    for i in 0..3 {
        tx.push_batch(&[i], i, i).unwrap();
        rx.drain_into(&mut FnSink(|_: &[u64]| Ok(()))).unwrap();
    }
    for i in 3..5 {
        tx.push_batch(&[i], i, i).unwrap();
    }
    let mut calls = 0;
    assert_eq!(
        rx.drain_into(&mut FnSink(|region: &[u64]| {
            assert_eq!(region, [3]);
            calls += 1;
            tx.push_batch(&[5], 5, 5).unwrap();
            Err(DspLengthMismatch)
        })),
        Err(DspLengthMismatch)
    );
    assert_eq!(calls, 1);
    assert_eq!(rx.len(), 1);
    assert_eq!(
        rx.drain_into(&mut FnSink(|region: &[u64]| {
            assert_eq!(region, [5]);
            Ok(())
        })),
        Ok(1)
    );
}
