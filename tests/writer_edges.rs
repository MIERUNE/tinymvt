mod support;
use tinymvt::{
    codec::encode_into,
    vector_tile::{
        Tile,
        tile::{Feature, Layer},
    },
};

#[test]
fn writer_matches_prost_for_all_varint_widths() {
    // Include unknown enum values here to exercise protobuf passthrough.
    let words = vec![
        0,
        127,
        128,
        16383,
        16384,
        (1 << 21) - 1,
        1 << 21,
        (1 << 28) - 1,
        1 << 28,
        u32::MAX,
    ];
    let features = [
        None,
        Some(0),
        Some(3),
        Some(127),
        Some(128),
        Some(-1),
        Some(i32::MIN),
    ]
    .into_iter()
    .map(|ty| Feature {
        id: Some(u64::MAX),
        r#type: ty,
        tags: words.clone(),
        geometry: words.clone(),
    })
    .collect();
    let tile = Tile {
        layers: vec![Layer {
            name: "test".into(),
            version: 2,
            extent: Some(u32::MAX),
            features,
            ..Default::default()
        }],
    };
    let mut bytes = Vec::new();
    encode_into(&tile, &mut bytes);
    assert_eq!(bytes, support::reference_encode(&tile));
}
