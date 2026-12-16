# tinymvt-rs

[![codecov](https://codecov.io/gh/MIERUNE/tinymvt/graph/badge.svg?token=HSPd9MRmxC)](https://codecov.io/gh/MIERUNE/tinymvt)
![Crates.io Version](https://img.shields.io/crates/v/tinymvt)

`tinymvt` reads and writes Mapbox Vector Tiles (MVT) in Rust.

Licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

[Benchmarks](benchmarks/README.md)

## Read

`TileRef` borrows strings from the input and decodes geometry on demand. For an owned tile, see the [decoding example](examples/dump_mvt.rs).

```rust
use tinymvt::codec::TileRef;

let bytes = std::fs::read("tests/fixtures/make_tile.pbf").unwrap();
let tile = TileRef::select(&bytes, |name| name == "road").unwrap();
assert_eq!(tile.layers[0].features.len(), 3);
```

## Write

`TileWriter` writes features directly to a byte buffer. To build or edit an owned `vector_tile::Tile`, see the [encoding example](examples/demo.rs).

```rust
use tinymvt::codec::{GeometryType, TileWriter};

let center = [2048, 2048];
let mut bytes = Vec::new();
TileWriter::new(&mut bytes).layer("places", 2, Some(4096), |layer| {
    layer
        .feature_paths(None, GeometryType::Point, &[], [[center]])
        .unwrap();
});
```
