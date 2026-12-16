use tinymvt::codec::{Error, TileRef};

fn field(tag: u8, body: &[u8]) -> Vec<u8> {
    assert!(body.len() < 128);
    let mut bytes = vec![tag, body.len() as u8];
    bytes.extend_from_slice(body);
    bytes
}

fn tile(fields: &[u8]) -> Vec<u8> {
    let mut layer = vec![10, 1, b'x', 120, 2];
    layer.extend_from_slice(fields);
    field(26, &layer)
}

#[test]
fn packed_values_cannot_span_wire_fields() {
    for feature in [
        &[18, 1, 128, 18, 2, 0, 0][..],
        &[18, 1, 128, 16, 0, 16, 0],
        &[24, 1, 34, 2, 9, 128, 34, 2, 0, 2],
        &[24, 1, 34, 2, 9, 128, 32, 0, 32, 2],
    ] {
        let bytes = tile(&field(18, feature));
        assert_eq!(TileRef::parse(&bytes).unwrap_err(), Error::Truncated);
    }
}

#[test]
fn complete_multibyte_values_can_be_split_between_commands() {
    let bytes = tile(&field(18, &[24, 1, 34, 3, 9, 128, 1, 34, 0, 32, 129, 1]));
    let parsed = TileRef::parse(&bytes).unwrap();
    let mut points = vec![];
    let mut ends = vec![];
    parsed.layers[0].features[0]
        .append_paths(&mut points, &mut ends)
        .unwrap();
    assert_eq!(points, [[64, -65]]);
    assert_eq!(ends, [1]);
}

#[test]
fn known_fields_reject_wrong_wire_types() {
    for bytes in [
        vec![24, 1],                // Tile.layers
        tile(&[16, 0]),             // Layer.features
        tile(&[122, 0]),            // Layer.version
        tile(&field(18, &[10, 0])), // Feature.id
        tile(&field(34, &[8, 0])),  // Value.string_value
    ] {
        assert_eq!(TileRef::parse(&bytes).unwrap_err(), Error::Field);
    }
}

#[test]
fn unknown_fields_and_skipped_layer_contents_do_not_block_decoding() {
    // Unknown fixed-width, varint and byte fields.
    let extensions = [49, 0, 0, 0, 0, 0, 0, 0, 0, 56, 0, 66, 1, 2, 77, 0, 0, 0, 0];
    let mut data = tile(&[16, 0]);
    data.extend(field(
        26,
        &[&extensions[..], &[10, 1, b'y', 120, 2]].concat(),
    ));
    let index = TileRef::index(&data).unwrap();
    assert_eq!(index[0].decode().unwrap_err(), Error::Field);
    assert_eq!(index[1].decode().unwrap().name, "y");
    let selected = TileRef::select(&data, |name| name == "y").unwrap();
    assert_eq!(selected.layers.len(), 1);
}

#[test]
fn single_point_requires_a_complete_point_and_no_trailing_commands() {
    use tinymvt::codec::{GeometryRef, GeometryType};

    let one = |bytes: &[u8]| GeometryRef::from_packed(GeometryType::Point, bytes).single_point();
    assert_eq!(one(&[9, 0, 0]), Some([0, 0]));
    assert_eq!(one(&[9, 129, 1, 128, 2]), Some([-65, 128]));
    for commands in [
        &[][..],
        &[9, 0],
        &[9, 1, 128],
        &[9, 0, 0, 0],
        &[17, 2, 4, 6, 8],
        &[9, 2, 4, 9, 6, 8],
        &[9, 255, 255, 255, 255, 16, 0],
    ] {
        assert_eq!(one(commands), None);
    }
    assert_eq!(
        GeometryRef::from_packed(GeometryType::LineString, &[9, 0, 0]).single_point(),
        None
    );
}
