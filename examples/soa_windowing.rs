#[path = "common/window_projection.rs"]
mod window_projection;
use window_projection::WindowProjection;
mod common;
use common::DynamicBandStage;
use pulsr::{channel_soa, BackpressurePolicy, FnSink};

fn main() {
    for dim in [64, 128, 256] {
        let builder = channel_soa::<f32>(256, 1024).window(512, 256);
        let mut buffer = builder
            .allocate_local_soa_buffer(BackpressurePolicy::RejectNewest)
            .unwrap();
        let mut windows = 0;
        let mut pipeline = builder
            .stage(WindowProjection(DynamicBandStage::new(dim)))
            .sink(FnSink(|bands: &[f32]| {
                assert_eq!(bands.len(), dim);
                assert_eq!(bands.iter().sum::<f32>(), 512.);
                windows += 1;
                Ok(())
            }))
            .build()
            .unwrap();
        for batch in 0..4 {
            let times: [u64; 256] = core::array::from_fn(|i| batch * 256 + i as u64);
            buffer.push_soa_batch(&times, &[1.; 256]).unwrap();
        }
        assert_eq!(buffer.drain_into(&mut pipeline), Ok(1024));
        assert_eq!(windows, 3);
    }
}
