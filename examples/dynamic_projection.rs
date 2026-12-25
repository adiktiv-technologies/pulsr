mod common;
use common::DynamicBandStage;
use pulsr::{channel, FnSink, PassThrough};
fn main() {
    for dim in [64, 128, 256] {
        let mut pipeline = channel::<f32>(256, 1024)
            .stage(DynamicBandStage::new(dim))
            .stage(PassThrough)
            .sink(FnSink(|frame: &[f32]| {
                assert_eq!(frame.len(), dim);
                assert_eq!(frame.iter().sum::<f32>(), 256.);
                Ok(())
            }))
            .build()
            .unwrap();
        pipeline.push(&[1.; 256]).unwrap();
    }
}
