mod support;
use tinymvt::{
    codec::{Error, TileRef, ValueRef, encode_into},
    vector_tile::{
        Tile,
        tile::{Feature, GeometryType, Layer, Value},
    },
};

fn sample(kind: GeometryType, geometry: Vec<u32>) -> Tile {
    Tile {
        layers: vec![Layer {
            name: "道路".into(),
            version: 2,
            extent: Some(8192),
            keys: vec!["class".into()],
            values: vec![Value {
                string_value: Some("road".into()),
                ..Default::default()
            }],
            features: vec![Feature {
                id: Some(u64::MAX),
                tags: vec![0, 0],
                r#type: Some(kind as i32),
                geometry,
            }],
        }],
    }
}

#[test]
fn layer_index_and_feature_views() {
    let mut tile = sample(GeometryType::Point, vec![17, 4, 1, 2, 6]);
    tile.layers.push(Layer {
        name: "other".into(),
        version: 1,
        ..Default::default()
    });
    let bytes = support::reference_encode(&tile);
    let index = TileRef::index(&bytes).unwrap();
    assert_eq!(index.len(), 2);
    assert_eq!(index[1].decode().unwrap().extent, 4096);
    let view = TileRef::select(&bytes, |n| n == "道路").unwrap();
    assert_eq!(view.layers.len(), 1);
    let l = &view.layers[0];
    assert_eq!(l.extent, 8192);
    let f = &l.features[0];
    assert_eq!(f.id, Some(u64::MAX));
    let mut tags = vec![];
    f.visit_tags(l, |k, v| {
        tags.push((l.keys[k as usize], l.values[v as usize]))
    })
    .unwrap();
    assert_eq!(tags, [("class", ValueRef::String("road"))]);
    let (mut pts, mut ends) = (vec![], vec![]);
    f.append_paths(&mut pts, &mut ends).unwrap();
    assert_eq!(pts, [[2, -1], [3, 2]]);
    assert_eq!(ends, [1, 2]);
}

#[test]
fn closing_ring_does_not_change_delta_origin() {
    let tile = sample(
        GeometryType::Polygon,
        vec![9, 2, 2, 18, 6, 0, 0, 4, 15, 9, 4, 0, 18, 2, 0, 0, 2, 15],
    );
    let bytes = support::reference_encode(&tile);
    let view = TileRef::parse(&bytes).unwrap();
    let (mut pts, mut ends) = (vec![[0, 0]], vec![1]);
    view.layers[0].features[0]
        .append_paths(&mut pts, &mut ends)
        .unwrap();
    assert_eq!(
        pts,
        [
            [0, 0],
            [1, 1],
            [4, 1],
            [4, 3],
            [1, 1],
            [6, 3],
            [7, 3],
            [7, 4],
            [6, 3]
        ]
    );
    assert_eq!(ends, [1, 5, 9]);
}

#[test]
fn repeated_fields_can_mix_wire_formats() {
    let feature = [32, 9, 16, 0, 34, 2, 2, 4, 18, 1, 0, 24, 1, 8, 42];
    let mut layer = vec![18, feature.len() as u8];
    layer.extend(feature);
    layer.extend([10, 1, b'x', 26, 1, b'k', 34, 2, 56, 1, 120, 2]);
    let mut bytes = vec![26, layer.len() as u8];
    bytes.extend(layer);
    let view = TileRef::parse(&bytes).unwrap();
    let l = &view.layers[0];
    let f = &l.features[0];
    let mut pairs = vec![];
    f.visit_tags(l, |k, v| pairs.push((k, v))).unwrap();
    assert_eq!(pairs, [(0, 0)]);
    let (mut pts, mut ends) = (vec![], vec![]);
    f.append_paths(&mut pts, &mut ends).unwrap();
    assert_eq!(pts, [[1, 2]]);
    assert_eq!(f.id, Some(42));
}

#[test]
fn invalid_tags_and_geometry_are_checked_on_access() {
    for commands in [
        vec![9, 2],
        vec![9, 2, 2, 0xffff_fffa],
        vec![9, 0xffff_fffe, 0, 10, 2, 0],
    ] {
        let mut tile = sample(GeometryType::LineString, commands);
        tile.layers[0].features[0].tags = vec![1, 0];
        let bytes = support::reference_encode(&tile);
        let view = TileRef::parse(&bytes).unwrap();
        let l = &view.layers[0];
        let f = &l.features[0];
        assert_eq!(f.visit_tags(l, |_, _| unreachable!()), Err(Error::Tag));
        let (mut pts, mut ends) = (vec![[1, 2]], vec![1]);
        assert!(f.append_paths(&mut pts, &mut ends).is_err());
        assert_eq!(pts, [[1, 2]]);
        assert_eq!(ends, [1]);
    }
}

#[test]
fn malformed_messages_and_overlong_varints() {
    for bytes in [
        &[0][..],
        &[26, 4, 10, 1, b'x'],
        &[26, 3, 10, 1, 255],
        &[128; 10],
        &[26, 255, 255, 255, 255, 16],
    ] {
        assert!(TileRef::parse(bytes).is_err());
    }
    let data = include_bytes!("fixtures/make_tile.pbf");
    for end in 0..data.len() {
        let _ = TileRef::parse(&data[..end]);
    }
}

#[test]
fn dictionaries_preserve_scalar_types() {
    let mut tile = sample(GeometryType::Point, vec![9, 0, 0]);
    tile.layers[0].values = vec![
        Value {
            float_value: Some(1.5),
            ..Default::default()
        },
        Value {
            double_value: Some(-0.25),
            ..Default::default()
        },
        Value {
            int_value: Some(-3),
            ..Default::default()
        },
        Value {
            uint_value: Some(u64::MAX),
            ..Default::default()
        },
        Value {
            sint_value: Some(i64::MIN),
            ..Default::default()
        },
        Value {
            bool_value: Some(true),
            ..Default::default()
        },
    ];
    let mut bytes = vec![];
    encode_into(&tile, &mut bytes);
    assert_eq!(bytes, support::reference_encode(&tile));
    let view = TileRef::parse(&bytes).unwrap();
    assert_eq!(
        view.layers[0].values,
        [
            ValueRef::Float(1.5),
            ValueRef::Double(-0.25),
            ValueRef::Int(-3),
            ValueRef::Uint(u64::MAX),
            ValueRef::Sint(i64::MIN),
            ValueRef::Bool(true)
        ]
    );
}

#[test]
fn writer_reuses_buffer_and_matches_prost_at_prefix_boundaries() {
    let mut bytes = vec![255; 100];
    let fixture = support::reference_decode(include_bytes!("fixtures/make_tile.pbf")).unwrap();
    encode_into(&fixture, &mut bytes);
    assert_eq!(bytes, support::reference_encode(&fixture));
    for n in [0, 1, 127, 128, 129, 16383, 16384, 16385] {
        let tile = sample(GeometryType::LineString, vec![1; n]);
        encode_into(&tile, &mut bytes);
        assert_eq!(bytes, support::reference_encode(&tile));
    }
    encode_into(&Tile::default(), &mut bytes);
    assert!(bytes.is_empty());
}

#[test]
fn borrowed_and_owned_features_share_geometry_type() {
    use tinymvt::{codec, vector_tile::tile};
    let mut feature = tile::Feature::default();
    feature.set_type(codec::GeometryType::LineString);
    let kind: tile::GeometryType = feature.r#type();
    assert_eq!(kind.as_str_name(), "LINESTRING");
    assert_eq!(
        kind.decode_paths(&[9, 0, 0, 10, 2, 4]).unwrap(),
        [vec![[0, 0], [1, 2]]]
    );
}
