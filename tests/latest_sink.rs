use pulsr::*;
#[test]
fn cadence() {
    let mut s = LatestStateSink::<usize>::allocate(97).unwrap();
    assert_eq!(s.dim(), 97);
    assert!(!s.has_value());
    assert!(s.latest().is_none());
    let base = s.as_ptr();
    if cfg!(feature = "simd") {
        assert_eq!(base as usize % 64, 0);
    }
    <_ as Sink<SliceFamily<usize>>>::send(&mut s, &[1; 97]).unwrap();
    assert_eq!(s.latest().unwrap().meta, BatchMeta::single(0, 0, 0));
    for i in 2..=1024 {
        <_ as Sink<TrackedSliceFamily<usize>>>::send(
            &mut s,
            TrackedSlice {
                meta: BatchMeta::single(i, 7, 9),
                values: &[i as usize; 97],
            },
        )
        .unwrap();
    }
    let meta = BatchMeta::single(1024, 7, 9);
    for _ in 0..3 {
        assert_eq!(
            s.latest(),
            Some(TrackedSlice {
                meta,
                values: &[1024; 97]
            })
        );
        assert_eq!(s.latest_values().unwrap().as_ptr(), base);
    }
    assert_eq!(
        <_ as Sink<WindowedFamily<usize>>>::send(
            &mut s,
            WindowedSlice {
                meta: BatchMeta::single(3, 0, 1),
                values: &[1; 96]
            }
        ),
        Err(PulseError::DspLengthMismatch)
    );
    assert_eq!(
        s.latest(),
        Some(TrackedSlice {
            meta,
            values: &[1024; 97]
        })
    );
    assert_eq!(s.updates(), 1024);
    s.clear();
    assert!(!s.has_value());
    assert_eq!(s.latest_values(), None);
    assert_eq!(s.updates(), 1024);
    assert_eq!(s.as_ptr(), base);
    <_ as Sink<WindowedFamily<usize>>>::send(
        &mut s,
        WindowedSlice {
            meta,
            values: &[3; 97],
        },
    )
    .unwrap();
    assert_eq!(s.latest_values().unwrap(), &[3; 97]);
    assert_eq!(s.updates(), 1025);
}
#[test]
fn invalid_storage() {
    for requested in [0, usize::MAX] {
        assert_eq!(
            LatestStateSink::<f32>::allocate(requested).err(),
            Some(AllocError::InvalidCapacity {
                requested,
                min_required: 1
            })
        );
    }
    assert_eq!(
        LatestStateSink::<()>::allocate(97).err(),
        Some(AllocError::InvalidCapacity {
            requested: 97,
            min_required: 1
        })
    );
}
