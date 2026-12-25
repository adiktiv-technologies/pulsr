use pulsr::{
    channel_soa, BackpressurePolicy, LatestStateSink, PulseError, ReductionMode, WindowFn,
};
use std::thread;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut engine = channel_soa::<f32>(256, 1024)
        .window(512, 256)
        .fft_real(WindowFn::Hann)
        .reduce_spectrum(97, ReductionMode::PowerMean)
        .sink(LatestStateSink::allocate(97)?)
        .build()?;
    let (mut tx, mut rx) = engine.allocate_spsc_soa_channel(BackpressurePolicy::SkipOldest)?;
    thread::scope(|scope| -> Result<(), PulseError> {
        scope.spawn(move || {
            for batch in 0..128 {
                let timestamps: [u64; 256] = core::array::from_fn(|i| batch * 256 + i as u64);
                let values =
                    timestamps.map(|t| (core::f32::consts::TAU * (t % 16) as f32 / 16.).cos());
                loop {
                    match tx.push_soa_batch(&timestamps, &values) {
                        Ok(_) => break,
                        Err(PulseError::Full) => thread::yield_now(),
                        Err(PulseError::Disconnected) => return,
                        Err(e) => panic!("invalid acquisition batch {e}"),
                    }
                }
            }
        });
        let mut seen = 0;
        loop {
            match rx.drain_into(&mut engine) {
                Ok(0) => thread::yield_now(),
                Ok(_) => {}
                Err(PulseError::Disconnected) => break,
                Err(error) => return Err(error),
            }
            // Poll the most recent vector once per engine tick.
            if engine.sink().updates() != seen {
                seen = engine.sink().updates();
                let state = engine.sink().latest().unwrap();
                assert_eq!(state.values.len(), 97);
                std::hint::black_box(state);
            }
        }
        assert_eq!(engine.sink().latest().unwrap().meta.id_end, 127);
        Ok(())
    })?;
    Ok(())
}
