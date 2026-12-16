use tinymvt::codec::{Error, GeometryType, TileRef, ValueRef};

fn tile(features: &[&[u8]]) -> Vec<u8> {
    let mut layer = vec![120, 2];
    for f in features {
        layer.extend([18, f.len() as u8]);
        layer.extend_from_slice(f);
    }
    layer.extend([10, 1, b'x', 26, 1, b'k', 34, 2, 56, 1]);
    let mut data = vec![26, layer.len() as u8];
    data.extend(layer);
    data
}

#[test]
fn rows_borrow_dictionaries_and_share_tags() {
    let data = tile(&[
        &[32, 9, 16, 0, 34, 2, 2, 4, 18, 1, 0, 24, 1, 8, 0],
        &[18, 4, 0, 0, 0, 0],
        &[],
    ]);
    let mut tags = vec![99; 32];
    let mut words = vec![99];
    let layer = TileRef::index(&data).unwrap()[0]
        .decode_into(&mut tags, |f, r| {
            f.decode_commands_into(&mut words)?;
            Ok((f.id, f.kind, r, words.clone()))
        })
        .unwrap();
    assert_eq!(layer.keys, ["k"]);
    assert!(data.as_ptr_range().contains(&layer.keys[0].as_ptr()));
    assert_eq!(layer.values, [ValueRef::Bool(true)]);
    assert_eq!(
        layer.features,
        [
            (Some(0), GeometryType::Point, 0..2, vec![9, 2, 4]),
            (None, GeometryType::Unknown, 2..6, vec![]),
            (None, GeometryType::Unknown, 6..6, vec![])
        ]
    );
    assert_eq!(tags, [0; 6]);
}

#[test]
fn malformed_tags_clear_output() {
    for f in [
        &[18, 1, 0][..],
        &[18, 2, 1, 0],
        &[18, 2, 0, 1],
        &[18, 3, 0, 128, 1],
        &[18, 3, 0, 128, 128],
        &[18, 2, 128, 1],
        &[18, 1, 128, 18, 1, 0],
        &[18, 5, 255, 255, 255, 255, 16],
    ] {
        let data = tile(&[&[18, 2, 0, 0], f]);
        let mut tags = vec![1];
        assert!(
            TileRef::index(&data).unwrap()[0]
                .decode_into(&mut tags, |_, _| Ok(()))
                .is_err()
        );
        assert!(tags.is_empty());
    }
}

#[test]
fn geometry_is_lazy_and_callback_errors_propagate() {
    let data = tile(&[&[18, 2, 0, 0, 34, 1, 128]]);
    let entry = TileRef::index(&data).unwrap()[0];
    let mut tags = vec![];
    entry.decode_into(&mut tags, |f, _| Ok(f.id)).unwrap();
    assert_eq!(tags, [0, 0]);
    assert_eq!(
        entry
            .decode_into(&mut tags, |f, _| f.decode_commands_into(&mut vec![]))
            .unwrap_err(),
        Error::Truncated
    );
    assert!(tags.is_empty());
}

#[test]
fn packed_command_boundaries() {
    let data = tile(&[&[
        34, 14, 1, 2, 3, 4, 128, 1, 255, 255, 255, 255, 15, 128, 128, 1,
    ]]);
    let mut words = vec![];
    TileRef::index(&data).unwrap()[0]
        .decode_into(&mut vec![], |f, _| f.decode_commands_into(&mut words))
        .unwrap();
    assert_eq!(words, [1, 2, 3, 4, 128, u32::MAX, 16384]);
}

#[test]
fn coordinate_overflow_is_an_error() {
    let words = [17, u32::MAX - 1, 0, 2, 0];
    assert!(
        tinymvt::geometry::GeometryDecoder::new(&words)
            .decode_points()
            .is_err()
    );
}

#[test]
fn skipped_layers_do_not_decode_feature_payloads() {
    let mut bytes = tile(&[&[0]]);
    bytes.extend(tile(&[&[8, 1]]));
    let entries = TileRef::index(&bytes).unwrap();
    assert_eq!(entries[0].decode().unwrap_err(), Error::Field);
    assert_eq!(
        entries[1]
            .decode_into(&mut vec![], |f, _| Ok(f.id))
            .unwrap()
            .features,
        [Some(1)]
    );
}

#[test]
fn defer_paths_until_after_filtering() {
    let bytes = tile(&[&[18, 2, 0, 0, 24, 2, 34, 8, 9, 0, 2, 18, 128, 1, 1, 2]]);
    let mut tags = vec![99];
    TileRef::visit_layers(&bytes, |entry| {
        let layer = entry.decode_into(&mut tags, |f, r| Ok((f, r)))?;
        let (feature, range) = &layer.features[0];
        assert_eq!(tags[range.clone()], [0, 0]);
        assert_eq!(feature.decode_paths().unwrap_err(), Error::Truncated);
        Ok(())
    })
    .unwrap();
}

#[test]
fn direct_paths_match_flat_coordinates() {
    for (kind, cmds) in [
        (1, &[17, 4, 1, 2, 6][..]),
        (2, &[9, 0, 2, 18, 128, 1, 1, 2, 0, 9, 2, 0, 10, 4, 2]),
        (
            3,
            &[9, 2, 2, 18, 6, 0, 0, 4, 15, 9, 4, 0, 18, 2, 0, 0, 2, 15],
        ),
    ] {
        let mut raw = vec![24, kind, 34, cmds.len() as u8];
        raw.extend(cmds);
        let data = tile(&[&raw]);
        let tile = TileRef::parse(&data).unwrap();
        let f = &tile.layers[0].features[0];
        let paths = f.decode_paths().unwrap();
        let (mut pts, mut ends) = (vec![], vec![]);
        f.append_paths(&mut pts, &mut ends).unwrap();
        assert_eq!(paths.len(), ends.len());
        let mut start = 0;
        for (path, end) in paths.iter().zip(ends) {
            assert_eq!(path, &pts[start..end]);
            start = end;
        }
        if kind == 2 {
            assert_eq!(paths[0], [[0, 1], [64, 0], [65, 0]]);
        }
    }
}

#[test]
fn visitor_propagates_errors_and_stops() {
    let bytes = tile(&[]).repeat(2);
    let mut count = 0;
    let result = TileRef::visit_layers(&bytes, |_| {
        count += 1;
        Err(Error::Tag)
    });
    assert_eq!(result, Err(Error::Tag));
    assert_eq!(count, 1);
}

#[test]
fn large_coordinate_deltas_and_overflow() {
    let data = tile(&[&[24, 1, 34, 9, 17, 254, 255, 255, 255, 15, 0, 2, 0]]);
    let view = TileRef::parse(&data).unwrap();
    let f = &view.layers[0].features[0];
    assert_eq!(f.decode_paths().unwrap_err(), Error::CoordinateOverflow);
    let (mut pts, mut ends) = (vec![[1, 2]], vec![1]);
    assert_eq!(
        f.append_paths(&mut pts, &mut ends),
        Err(Error::CoordinateOverflow)
    );
    assert_eq!(pts, [[1, 2]]);
    assert_eq!(ends, [1]);
}

#[test]
fn mixed_tag_index_widths_preserve_row_boundaries() {
    use tinymvt::vector_tile::{
        Tile,
        tile::{Feature, Layer, Value},
    };
    let indices = vec![0, 127, 127, 128, 1, 16383, 128, 0, 128, 128, 2, 16384, 3, 1];
    let bytes = Tile {
        layers: vec![Layer {
            name: "mixed".into(),
            keys: (0..=128).map(|i| i.to_string()).collect(),
            values: (0..=16384)
                .map(|i| Value {
                    int_value: Some(i),
                    ..Value::default()
                })
                .collect(),
            features: vec![
                Feature {
                    tags: indices.clone(),
                    ..Feature::default()
                },
                Feature::default(),
            ],
            ..Layer::default()
        }],
    }
    .encode_to_vec();
    let mut tags = vec![];
    let layer = TileRef::index(&bytes).unwrap()[0]
        .decode_into(&mut tags, |_, r| Ok(r))
        .unwrap();
    assert_eq!(tags, indices);
    assert_eq!(layer.features, [0..tags.len(), tags.len()..tags.len()]);
}

#[test]
fn retained_commands_join_packed_and_unpacked_fields() {
    let (kind, commands) = {
        let bytes = tile(&[&[24, 1, 34, 1, 9, 32, 6, 34, 1, 3]]);
        let tile = TileRef::parse(&bytes).unwrap();
        let f = &tile.layers[0].features[0];
        (f.kind, f.packed_commands().to_vec())
    };
    let mut points = vec![];
    let mut ends = vec![];
    tinymvt::codec::GeometryRef::from_packed(kind, &commands)
        .append_paths(&mut points, &mut ends)
        .unwrap();
    assert_eq!(points, [[3, -2]]);
    assert_eq!(ends, [1]);
    assert_eq!(kind.decode_paths(&commands).unwrap(), [vec![[3, -2]]]);
    assert_eq!(kind.decode_paths(&commands[..2]), Err(Error::Truncated));
}
