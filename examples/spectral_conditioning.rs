use pulsr::{channel_soa, BackpressurePolicy, LatestStateSink, ReductionMode, WindowFn};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for dim in [64, 128] {
        let builder = channel_soa::<f32>(256, 1024)
            .window(512, 256)
            .fft_real(WindowFn::Hann)
            .reduce_spectrum(dim, ReductionMode::PowerMean);
        let mut queue = builder.allocate_local_soa_buffer(BackpressurePolicy::RejectNewest)?;
        let mut pipe = builder.sink(LatestStateSink::allocate(dim)?).build()?;
        let mut cursor = 0;
        for burst in [1, 4, 2, 0, 3] {
            for _ in 0..burst {
                let times: [u64; 256] = core::array::from_fn(|i| cursor + i as u64);
                let samples = times.map(|t| (core::f32::consts::TAU * (t % 16) as f32 / 16.).cos());
                queue.push_soa_batch(&times, &samples)?;
                cursor += 256;
            }
            queue.drain_into(&mut pipe)?;
            // The consumer polls once per burst, even during silence.
            if let Some(state) = pipe.sink().latest() {
                assert_eq!(state.values.len(), dim);
                assert_eq!(state.meta.t_end, cursor - 1);
                assert!(state.values.iter().any(|&power| power > 0.));
            }
        }
        assert_eq!(pipe.sink().updates(), 9);
    }
    Ok(())
}
