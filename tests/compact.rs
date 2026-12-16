use tinymvt::codec::{GeometryRef, GeometryType};

#[test]
fn compact_paths_preserve_boundaries_bounds_and_errors() {
    for (kind, bytes) in [
        (GeometryType::Point, &[17, 1, 4, 2, 7][..]),
        (
            GeometryType::LineString,
            &[9, 5, 4, 10, 2, 1, 9, 1, 1, 10, 4, 6],
        ),
        (
            GeometryType::Polygon,
            &[9, 0, 0, 18, 2, 0, 0, 2, 15, 9, 2, 2, 18, 2, 0, 0, 2, 15],
        ),
    ] {
        for len in 0..=bytes.len() {
            let geometry = GeometryRef::from_packed(kind, &bytes[..len]);
            let mut points = Vec::new();
            let mut offsets = Vec::new();
            let reference = geometry.append_paths_with_offsets(&mut points, &mut offsets);
            let compact = geometry.decode_compact();
            assert_eq!(compact.as_ref().err(), reference.as_ref().err());
            assert_eq!(
                geometry.bounds(),
                compact.as_ref().map(|d| (d.min, d.max)).map_err(|&e| e)
            );
            if let Ok(decoded) = compact {
                assert_eq!(&*decoded.points, points);
                if offsets.len() == 2 {
                    assert!(decoded.offsets.is_empty());
                } else {
                    assert_eq!(&*decoded.offsets, offsets);
                }
                for axis in 0..2 {
                    assert_eq!(
                        decoded.min[axis],
                        points.iter().map(|p| p[axis]).min().unwrap()
                    );
                    assert_eq!(
                        decoded.max[axis],
                        points.iter().map(|p| p[axis]).max().unwrap()
                    );
                }
            }
        }
    }
}

#[test]
fn short_pair_checks_intermediate_overflow_and_rolls_back() {
    // i32::MAX followed by +1 and -1.
    let bytes = [9, 254, 255, 255, 255, 15, 0, 18, 2, 0, 1, 0];
    let g = GeometryRef::from_packed(GeometryType::LineString, &bytes);
    assert!(matches!(
        g.decode_compact(),
        Err(tinymvt::codec::Error::CoordinateOverflow)
    ));
    assert!(matches!(
        g.bounds(),
        Err(tinymvt::codec::Error::CoordinateOverflow)
    ));
    let mut points = vec![[5, 6]];
    let mut offsets = vec![0, 1];
    assert!(matches!(
        g.append_paths_with_offsets(&mut points, &mut offsets),
        Err(tinymvt::codec::Error::CoordinateOverflow)
    ));
    assert_eq!(points, [[5, 6]]);
    assert_eq!(offsets, [0, 1]);
    for n in 0..bytes.len() {
        assert!(
            GeometryRef::from_packed(GeometryType::LineString, &bytes[..n])
                .decode_compact()
                .is_err()
        );
    }
}
