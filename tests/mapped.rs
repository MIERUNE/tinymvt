use tinymvt::codec::{GeometryRef, GeometryType};

#[test]
fn mapped_paths_match_decoded_paths_and_restore_buffers() {
    for (kind, commands) in [
        (GeometryType::Point, &[17, 2, 4, 2, 2][..]),
        (
            GeometryType::LineString,
            &[9, 0, 0, 10, 2, 2, 9, 1, 1, 10, 4, 6],
        ),
        (
            GeometryType::Polygon,
            &[9, 0, 0, 18, 2, 0, 0, 2, 15, 9, 2, 2, 18, 2, 0, 0, 2, 15],
        ),
    ] {
        for len in 0..=commands.len() {
            let geometry = GeometryRef::from_packed(kind, &commands[..len]);
            let mut points = vec![[42., 17.]];
            let mut ends = vec![1];
            let map = |[x, y]: [i32; 2]| [x as f64 * 2., y as f64 * 2.];
            let result = geometry.append_paths_with_transform(&mut points, &mut ends, map);
            let expected = geometry.decode_paths();
            assert_eq!(result.is_ok(), expected.is_ok());
            let mut reference = vec![[42., 17.]];
            let mut offsets = vec![1];
            if let Ok(paths) = expected {
                for path in paths {
                    reference.extend(path.into_iter().map(map));
                    offsets.push(reference.len() as u32);
                }
            }
            assert_eq!(points, reference);
            assert_eq!(ends, offsets);
        }
    }
}

#[test]
fn mapped_pair_checks_intermediate_overflow() {
    let bytes = [9, 254, 255, 255, 255, 15, 0, 18, 2, 0, 1, 0];
    let g = GeometryRef::from_packed(GeometryType::LineString, &bytes);
    let mut points = vec![42.0];
    let mut ends = vec![0, 1];
    assert!(matches!(
        g.append_paths_with_transform(&mut points, &mut ends, |p| f64::from(p[0])),
        Err(tinymvt::codec::Error::CoordinateOverflow)
    ));
    assert_eq!(points, [42.0]);
    assert_eq!(ends, [0, 1]);
}

#[test]
fn transformed_offsets_include_the_initial_boundary_and_roll_back() {
    let point = GeometryRef::from_packed(GeometryType::Point, &[9, 2, 4]);
    let invalid = GeometryRef::from_packed(GeometryType::Point, &[9, 2, 4, 1]);
    let (mut points, mut offsets) = (Vec::new(), Vec::new());
    assert!(
        invalid
            .append_paths_with_transform(&mut points, &mut offsets, |p| p)
            .is_err()
    );
    assert!(points.is_empty() && offsets.is_empty());
    point
        .append_paths_with_transform(&mut points, &mut offsets, |p| p)
        .unwrap();
    assert_eq!(offsets, [0, 1]);
    point
        .append_paths_with_offsets(&mut points, &mut offsets)
        .unwrap();
    assert_eq!(offsets, [0, 1, 2]);
    offsets.clear();
    point
        .append_paths_with_transform(&mut points, &mut offsets, |p| p)
        .unwrap();
    assert_eq!(offsets, [2, 3]);
    offsets.pop();
    assert!(
        point
            .append_paths_with_transform(&mut points, &mut offsets, |_| panic!())
            .is_err()
    );
    assert_eq!(points, [[1, 2]; 3]);
    assert_eq!(offsets, [2]);
}

#[test]
fn packed_and_unpacked_commands_reject_the_same_invalid_shapes() {
    use tinymvt::{codec::Error, geometry::GeometryDecoder};
    for (kind, bytes) in [
        (GeometryType::Point, &[][..]),
        (GeometryType::Point, &[1]),
        (GeometryType::LineString, &[9, 0, 0, 2]),
        (GeometryType::Polygon, &[9, 0, 0, 10, 2, 2, 15]),
        (GeometryType::Polygon, &[9, 0, 0, 18, 2, 0, 0, 2, 23]),
        (GeometryType::Point, &[9, 2]),
    ] {
        let words = bytes.iter().copied().map(u32::from).collect::<Vec<_>>();
        let decoder = GeometryDecoder::new(&words);
        let err: Error = match kind {
            GeometryType::Point => decoder.decode_points().unwrap_err(),
            GeometryType::LineString => decoder.decode_line_strings().unwrap_err(),
            GeometryType::Polygon => decoder.decode_polygons().unwrap_err(),
            _ => unreachable!(),
        };
        assert_eq!(kind.decode_paths(bytes).unwrap_err(), err);
    }
    let decoder = GeometryDecoder::new(&[17, u32::MAX - 1, 0, 2, 0]);
    assert_eq!(decoder.decode_points(), Err(Error::CoordinateOverflow));
    assert_eq!(decoder.decode_points(), Err(Error::CoordinateOverflow));
}
