#![deny(unsafe_op_in_unsafe_fn)]
#[path = "../examples/common/mod.rs"]
mod common;
use common::DynamicBandStage;
use pulsr::{channel, BackpressurePolicy, FnSink, PassThrough, PulseError};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};
thread_local! {
    static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
}
struct Counter;
// SAFETY: system allocation contracts are forwarded unchanged. The
// constant TLS cell has no destructor and counts only the synchronous caller.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNT.with(|n| n.set(n.get().map(|i| i + 1)));
        // SAFETY: caller supplied a valid nonzero layout.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: same system allocator, pointer and original layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOC: Counter = Counter;
#[test]
fn hot_path() {
    let builder = channel::<f32>(256, 1024);
    let mut b = builder
        .allocate_local_buffer(BackpressurePolicy::SkipOldest)
        .unwrap();
    let mut calls = 0;
    let mut p = builder
        .stage(DynamicBandStage::new(128))
        .stage(PassThrough)
        .sink(FnSink(|out: &[f32]| {
            calls += 1;
            assert_eq!(out.len(), 128);
            std::hint::black_box(out);
            if calls % 3 == 2 {
                Err(PulseError::Disconnected)
            } else {
                Ok(())
            }
        }))
        .build()
        .unwrap();
    COUNT.set(Some(0));
    for _ in 0..2048 {
        for i in 0..5 {
            b.push_batch(&[1.; 256], i, i).unwrap();
        }
        assert_eq!(b.regions().1.len(), 256);
        assert_eq!(b.drain_into(&mut p), Err(PulseError::Disconnected));
        assert_eq!(b.drain_into(&mut p), Ok(256));
        // Move the empty cursor back to zero.
        for i in 0..3 {
            b.push_batch(&[1.; 256], i, i).unwrap();
        }
        b.consume(768).unwrap();
    }
    let allocations = COUNT.replace(None);
    assert_eq!(allocations, Some(0));
    assert_eq!(calls, 6144);
}

#[cfg(feature = "timeseries")]
#[test]
fn soa_hot_path() {
    use pulsr::{channel_soa, Bypassable, StageMode, WindowedSlice};
    let builder = channel_soa::<f32>(256, 1024).window(512, 256);
    let mut b = builder
        .allocate_local_soa_buffer(BackpressurePolicy::SkipOldest)
        .unwrap();
    let mut calls = 0;
    let mut p = builder
        .stage(Bypassable::new(PassThrough))
        .sink(FnSink(|w: WindowedSlice<'_, f32>| {
            assert_eq!(w.values.len(), 512);
            std::hint::black_box(w);
            calls += 1;
            if calls % 4 == 3 {
                Err(PulseError::Disconnected)
            } else {
                Ok(())
            }
        }))
        .build()
        .unwrap();
    COUNT.set(Some(0));
    for round in 0..2048 {
        p.stage_mut().1.set_mode(if round % 2 == 0 {
            StageMode::Active
        } else {
            StageMode::Bypass
        });
        for i in 0..5 {
            b.push_soa_batch(&[i; 256], &[1.; 256]).unwrap();
        }
        assert_eq!(b.regions().1.unwrap().values.len(), 256);
        assert_eq!(b.drain_into(&mut p), Err(PulseError::Disconnected));
        assert_eq!(b.len(), 256);
        assert_eq!(b.drain_into(&mut p), Ok(256));
        p.stage_mut().0 .1.reset();
        for i in 0..3 {
            b.push_soa_batch(&[i; 256], &[1.; 256]).unwrap();
        }
        b.consume(768).unwrap();
    }
    let allocations = COUNT.replace(None);
    assert_eq!(allocations, Some(0));
    assert_eq!(calls, 8192);
    assert_eq!(b.skipped_batches(), 2048);
}

#[cfg(all(feature = "timeseries", feature = "fft"))]
#[test]
fn spectral_hot_path() {
    use pulsr::{channel_soa, LatestStateSink, ReductionMode, StageMode, TrackedSlice, WindowFn};
    let builder = channel_soa::<f32>(256, 1024)
        .window(512, 256)
        .fft_real(WindowFn::Hann)
        .reduce_spectrum(128, ReductionMode::PowerMean);
    let mut b = builder
        .allocate_local_soa_buffer(BackpressurePolicy::SkipOldest)
        .unwrap();
    let mut pipe = builder
        .sink(LatestStateSink::allocate(128).unwrap())
        .build()
        .unwrap();
    let mut refused = channel_soa::<f32>(256, 1024)
        .window(512, 256)
        .fft_real(WindowFn::Hann)
        .reduce_spectrum(128, ReductionMode::PowerMean)
        .sink(FnSink(|_: TrackedSlice<'_, f32>| {
            Err(PulseError::Disconnected)
        }))
        .build()
        .unwrap();
    COUNT.set(Some(0));
    for i in 0..2048 {
        let bypass = i % 2 == 1;
        pipe.stage_mut().0 .1.set_mode(if bypass {
            StageMode::Bypass
        } else {
            StageMode::Active
        });
        let prior = pipe.sink().updates();
        for t in 0..5 {
            b.push_soa_batch(&[t; 256], &[1.; 256]).unwrap();
        }
        assert_eq!(b.regions().1.unwrap().values.len(), 256);
        assert_eq!(b.drain_into(&mut refused), Err(PulseError::Disconnected));
        assert_eq!(b.len(), 1024);
        assert_eq!(b.drain_into(&mut pipe), Ok(1024));
        assert_eq!(pipe.sink().updates(), prior + if bypass { 0 } else { 3 });
        let state = pipe.sink().latest().unwrap();
        assert_eq!(state.values.len(), 128);
        assert_eq!((state.meta.t_start, state.meta.t_end), (3, 4));
        std::hint::black_box(state);
        pipe.stage_mut().0 .0 .1.reset();
        refused.stage_mut().0 .0 .1.reset();
        for t in 0..3 {
            b.push_soa_batch(&[t; 256], &[1.; 256]).unwrap();
        }
        b.consume(768).unwrap();
    }
    assert_eq!(COUNT.replace(None), Some(0));
    assert_eq!(pipe.sink().updates(), 3072);
}

#[cfg(all(feature = "spsc", feature = "timeseries", feature = "fft"))]
#[test]
fn spsc_spectral_hot_path() {
    use pulsr::{channel_soa, LatestStateSink, ReductionMode, WindowFn};
    let mut pipe = channel_soa::<f32>(256, 1024)
        .window(512, 256)
        .fft_real(WindowFn::Hann)
        .reduce_spectrum(97, ReductionMode::PowerMean)
        .sink(LatestStateSink::allocate(97).unwrap())
        .build()
        .unwrap();
    let (mut tx, mut rx) = pipe
        .allocate_spsc_soa_channel(BackpressurePolicy::SkipOldest)
        .unwrap();
    COUNT.set(Some(0));
    for round in 0..2048 {
        for t in 0..5 {
            tx.push_soa_batch(&[round * 5 + t; 256], &[t as f32; 256])
                .unwrap();
        }
        assert_eq!(rx.drain_into(&mut pipe), Ok(1024));
        let state = pipe.sink().latest().unwrap();
        assert_eq!(state.values.len(), 97);
        assert_eq!(state.meta.id_end, round * 5 + 4);
        std::hint::black_box(state);
    }
    let allocations = COUNT.replace(None);
    assert_eq!(allocations, Some(0));
    assert_eq!(rx.skipped_batches(), 2048);
    assert_eq!(pipe.sink().updates(), 8191);
}
