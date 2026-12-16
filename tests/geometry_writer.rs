use tinymvt::{
    codec::{Error, GeometryType, TileRef, TileWriter},
    geometry::GeometryEncoder,
    vector_tile::Tile,
};

#[test]
fn failure_preserves_commands_and_cursor() {
    let mut g = GeometryEncoder::with_capacity(32);
    g.add_points([[3, 4]]).unwrap();
    let addr = g.as_slice().as_ptr();
    for ring in [
        vec![[1, 2]],
        vec![[1, 2], [3, 4]],
        vec![[1, 2]; 3],
        vec![[0, 0], [1, 1], [0, 0]],
    ] {
        assert_eq!(g.add_ring(ring), Err(Error::Geometry));
    }
    assert_eq!(
        g.add_line_string([[0, 0], [i32::MAX, 1], [i32::MIN, 1]]),
        Err(Error::CoordinateOverflow)
    );
    assert_eq!(
        g.add_points([[1, i32::MAX], [1, -2]]),
        Err(Error::CoordinateOverflow)
    );
    g.add_points([[5, 4]]).unwrap();
    assert_eq!(g.as_slice(), [9, 6, 8, 9, 4, 0]);
    g.clear();
    g.add_points([[1, 2]]).unwrap();
    assert_eq!(g.as_slice(), [9, 2, 4]);
    assert_eq!(g.as_slice().as_ptr(), addr);
}

#[test]
fn ring_closure_and_cursor_are_shared_by_both_writers() {
    let ring = [[0, 0], [8, 0], [8, 8], [0, 0], [0, 0]];
    let other = [[9, 8], [12, 8], [12, 10], [9, 8], [10, 9]];
    let mut g = GeometryEncoder::new();
    g.add_ring(ring).unwrap();
    g.add_ring(other).unwrap();
    let mut bytes = vec![];
    TileWriter::new(&mut bytes).layer("polygon", 2, None, |layer| {
        layer
            .feature_paths(Some(2), GeometryType::Polygon, &[], [ring, other])
            .unwrap();
        assert_eq!(
            layer.feature_paths(None, GeometryType::Polygon, &[], [&ring[..], &ring[..2]]),
            Err(Error::Geometry)
        );
        assert_eq!(
            layer.feature_paths(None, GeometryType::Point, &[], [[[0, i32::MAX], [1, -2]]]),
            Err(Error::CoordinateOverflow)
        );
        assert_eq!(
            layer.feature_paths(None, GeometryType::Point, &[1], [[[1, 2]]]),
            Err(Error::Tag)
        );
        assert_eq!(
            layer.feature_paths(
                None,
                GeometryType::LineString,
                &[],
                [Vec::<[i32; 2]>::new()]
            ),
            Err(Error::Geometry)
        );
        layer.feature(None, Some(3), &[], g.as_slice());
    });
    let tile = TileRef::parse(&bytes).unwrap();
    let rows = &tile.layers[0].features;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].packed_commands(), rows[1].packed_commands());
    let paths = rows[0].decode_paths().unwrap();
    assert_eq!(paths[0], ring[..4]);
    assert_eq!(paths[1][..5], other);
    assert_eq!(paths[1][5], other[0]);
}

#[test]
fn command_and_message_length_boundaries() {
    for n in [1, 2, 15, 16, 17, 127, 128, 2047, 2048, 2049, 8192] {
        let points = (0..n).map(|x| [x, -x]);
        for kind in [GeometryType::Point, GeometryType::LineString] {
            let mut g = GeometryEncoder::new();
            if kind == GeometryType::Point {
                g.add_points(points.clone()).unwrap()
            } else {
                g.add_line_string(points.clone()).unwrap()
            }
            let mut a = vec![];
            let mut b = vec![];
            TileWriter::new(&mut a).layer("a", 2, None, |l| {
                l.feature_paths(Some(42), kind, &[0, 0], [points.clone()])
                    .unwrap()
            });
            TileWriter::new(&mut b).layer("a", 2, None, |l| {
                l.feature(Some(42), Some(kind as i32), &[0, 0], g.as_slice())
            });
            assert_eq!(a, b);
            assert_eq!(
                Tile::decode(&a).unwrap().layers[0].features[0].geometry,
                g.as_slice()
            );
        }
    }
}
