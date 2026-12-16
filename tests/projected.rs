use tinymvt::{
    codec::{Error, GeometryBuffer, GeometryType, TileRef, ValueRef},
    vector_tile::{
        Tile,
        tile::{Feature, Layer, Value},
    },
};

fn sample(tags: Vec<u32>) -> Vec<u8> {
    Tile {
        layers: vec![Layer {
            version: 2,
            name: "roads".into(),
            keys: ["unused", "a", "b"].map(String::from).to_vec(),
            values: (0..4)
                .map(|n| Value {
                    uint_value: Some(n),
                    ..Default::default()
                })
                .collect(),
            features: vec![
                Feature {
                    id: Some(0),
                    r#type: Some(1),
                    tags,
                    geometry: vec![17, 2, 4, 2, 2],
                },
                Feature {
                    id: None,
                    r#type: Some(2),
                    tags: vec![1, 3, 2, 1],
                    geometry: vec![9, 0, 0, 10, 2, 2],
                },
            ],
            ..Default::default()
        }],
    }
    .encode_to_vec()
}

#[test]
fn projected_keys_preserve_duplicates_and_shared_values() {
    let data = sample(vec![0, 0, 2, 3, 1, 1, 2, 3]);
    let mut tags = vec![99];
    let mut calls = 0;
    let layer = TileRef::index(&data).unwrap()[0]
        .decode_selected(
            &mut tags,
            |key| {
                calls += 1;
                key != "unused"
            },
            |id, g, r| Ok((id, g, r)),
        )
        .unwrap();
    assert_eq!(calls, 3);
    assert_eq!(layer.keys, ["a", "b"]);
    assert_eq!(layer.values, [ValueRef::Uint(3), ValueRef::Uint(1)]);
    assert_eq!(tags, [1, 0, 0, 1, 1, 0, 0, 0, 1, 1]);
    let (id, g, r) = &layer.features[0];
    assert_eq!(*id, Some(0));
    assert_eq!(g.kind(), GeometryType::Point);
    assert_eq!(r, &(0..6));
    assert_eq!(layer.features[1].0, None);
    assert_eq!(layer.features[1].2, 6..10);
}

#[test]
fn no_keys_still_returns_every_geometry() {
    let data = sample(vec![0, 0]);
    let mut tags = vec![99];
    let mut buffer = GeometryBuffer::default();
    let layer = TileRef::index(&data).unwrap()[0]
        .decode_selected(
            &mut tags,
            |_| false,
            |_, g, r| {
                assert_eq!(r, 0..0);
                buffer.push(&g)
            },
        )
        .unwrap();
    assert!(tags.is_empty() && layer.keys.is_empty() && layer.values.is_empty());
    assert_eq!(layer.features, [0, 1]);
    assert_eq!(buffer.len(), 2);
    assert_eq!(
        buffer.get(0).unwrap().collect::<Vec<_>>(),
        [&[[1, 2]], &[[2, 3]]]
    );
    assert_eq!(buffer.get(1).unwrap().next().unwrap(), [[0, 0], [1, 1]]);
    assert!(buffer.get(2).is_none());
    buffer.clear();
    assert!(buffer.is_empty() && buffer.get(0).is_none());
}

#[test]
fn rejected_tags_and_callback_errors_clear_output() {
    for raw in [vec![0, 7], vec![4, 0], vec![0, 0, 1]] {
        let data = sample(raw);
        let mut tags = vec![1];
        let layer = TileRef::index(&data).unwrap()[0].decode_selected(
            &mut tags,
            |_| false,
            |_, _, _| Ok(()),
        );
        assert_eq!(layer.unwrap_err(), Error::Tag);
        assert!(tags.is_empty());
    }
    let bytes = sample(vec![0, 0]);
    let mut tags = vec![];
    let result = TileRef::index(&bytes).unwrap()[0].decode_selected(
        &mut tags,
        |_| true,
        |id, _, _| id.ok_or(Error::Layer),
    );
    assert_eq!(result.unwrap_err(), Error::Layer);
    assert!(tags.is_empty());
}

#[test]
fn fragmented_geometry_survives_feature_and_failed_append() {
    let bytes = [
        26, 28, 10, 1, b'x', 120, 2, 18, 9, 24, 1, 32, 9, 34, 3, 128, 1, 2, 18, 10, 24, 1, 34, 6,
        17, 2, 4, 128, 128, 128,
    ];
    let layer = TileRef::index(&bytes).unwrap()[0].decode().unwrap();
    let mut it = layer.features.into_iter();
    let good = it.next().unwrap().into_geometry();
    let bad = it.next().unwrap();
    let mut buffer = GeometryBuffer::default();
    assert_eq!(buffer.push(&good), Ok(0));
    assert_eq!(buffer.push(&bad.geometry()), Err(Error::Truncated));
    assert_eq!(buffer.push(&good), Ok(1));
    for i in 0..2 {
        assert_eq!(buffer.get(i).unwrap().collect::<Vec<_>>(), [&[[64, 1]]]);
    }
}

#[test]
fn owned_commands_survive_tile_drop() {
    let owned = {
        let bytes = sample(vec![1, 2]);
        let view = TileRef::parse(&bytes).unwrap();
        let f = &view.layers[0].features[0];
        assert_eq!(
            f.kind.decode_paths(f.packed_commands()).unwrap(),
            f.decode_paths().unwrap()
        );
        f.geometry().into_owned()
    };
    assert_eq!(owned.kind(), GeometryType::Point);
    assert_eq!(owned.decode_paths().unwrap(), [vec![[1, 2]], vec![[2, 3]]]);
}

#[test]
fn offsets_share_boundaries_and_roll_back_on_failure() {
    use tinymvt::codec::GeometryRef;
    let data = sample(vec![]);
    let tile = TileRef::parse(&data).unwrap();
    let rows = &tile.layers[0].features;
    let mut buffer = GeometryBuffer::default();
    let mut points = vec![];
    let mut offsets = vec![];
    let bad = GeometryRef::from_packed(GeometryType::Point, &[17, 2, 2, 2]);
    for row in [&rows[0], &rows[1], &rows[0]] {
        let before = (points.clone(), offsets.clone());
        assert!(
            bad.append_paths_with_offsets(&mut points, &mut offsets)
                .is_err()
        );
        assert_eq!((&points, &offsets), (&before.0, &before.1));
        row.append_paths_with_offsets(&mut points, &mut offsets)
            .unwrap();
        buffer.push(&row.geometry()).unwrap();
    }
    assert_eq!(offsets, [0, 1, 2, 4, 5, 6]);
    let (all, middle) = buffer.feature_parts(1).unwrap();
    assert_eq!(all, points);
    assert_eq!(middle, [2, 4]);
    assert_eq!(buffer.get(1).unwrap().next().unwrap(), &[[0, 0], [1, 1]]);
    assert!(buffer.feature_parts(3).is_none());
    buffer.clear();
    buffer.push(&rows[1].geometry()).unwrap();
    assert_eq!(buffer.feature_parts(0).unwrap().1, [0, 2]);
}

#[test]
fn direct_writer_matches_owned_encoding() {
    use tinymvt::codec::TileWriter;
    let mut tile = Tile::decode(&sample(vec![0, 0])).unwrap();
    tile.layers[0].features[0].geometry = vec![u32::MAX; 16384];
    tile.layers[0].extent = Some(8192);
    tile.layers.push(Layer {
        name: "empty".into(),
        version: 1,
        ..Default::default()
    });
    let mut out = vec![99; 100];
    let mut writer = TileWriter::new(&mut out);
    for l in &tile.layers {
        writer.layer(&l.name, l.version, l.extent, |w| {
            for f in &l.features {
                w.feature(f.id, f.r#type, &f.tags, &f.geometry);
            }
            for k in &l.keys {
                w.key(k);
            }
            for v in &l.values {
                w.value(v);
            }
        });
    }
    assert_eq!(out, tile.encode_to_vec());
    assert_eq!(Tile::decode(&out).unwrap(), tile);
}

#[test]
fn lazy_values_skip_only_unused_payloads() {
    let mut bytes = sample(vec![0, 0, 1, 1, 1, 1]);
    let mut tags = vec![];
    let entry = TileRef::index(&bytes).unwrap()[0];
    let strict = entry
        .decode_selected(&mut tags, |k| k == "a", |id, _, r| Ok((id, r)))
        .unwrap();
    let expected = tags.clone();
    let lazy = entry
        .decode_selected_lazy_values(&mut tags, |k| k == "a", |id, _, r| Ok((id, r)))
        .unwrap();
    assert_eq!(lazy.values, strict.values);
    assert_eq!(lazy.features, strict.features);
    assert_eq!(tags, expected);
    // Change value 0 from a uint to a truncated length-delimited field.
    let pos = bytes.windows(4).position(|b| b == [34, 2, 40, 0]).unwrap();
    bytes[pos + 2] = 10;
    bytes[pos + 3] = 5;
    let entry = TileRef::index(&bytes).unwrap()[0];
    assert!(
        entry
            .decode_selected(&mut tags, |k| k == "a", |_, _, _| Ok(()))
            .is_err()
    );
    entry
        .decode_selected_lazy_values(&mut tags, |k| k == "a", |_, _, _| Ok(()))
        .unwrap();
    assert_eq!(tags, expected);
    assert!(
        entry
            .decode_selected_lazy_values(&mut tags, |_| true, |_, _, _| Ok(()))
            .is_err()
    );
    assert!(tags.is_empty());
}

#[test]
fn bulk_and_lazy_decode_check_skipped_indices() {
    for pair in [[u32::MAX, 0], [0, u32::MAX]] {
        let data = sample([[1, 1], pair, [1, 1]].concat());
        let e = TileRef::index(&data).unwrap()[0];
        let mut tags = vec![42];
        assert_eq!(
            e.decode_into(&mut tags, |_, _| Ok(())).unwrap_err(),
            Error::Tag
        );
        assert!(tags.is_empty());
        assert_eq!(
            e.decode_selected_lazy_values(&mut tags, |_| false, |_, _, _| Ok(()))
                .unwrap_err(),
            Error::Tag
        );
        assert!(tags.is_empty());
    }
}
