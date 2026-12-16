use fast_mvt::{MvtLazyReader, MvtReaderRef, MvtValueRef};
use geo_types::{Geometry, LineString, Polygon};
use prost::Message;

// The prost-generated types, kept as the reference model in the tests.
#[path = "../../tests/support/prost_tile.rs"]
mod prost_tile;
use std::{hint::black_box as observe, time::Instant};
use tinymvt::{
    codec::{TileRef, ValueRef, encode_into},
    vector_tile::Tile,
};

#[derive(Default, Debug, PartialEq)]
struct Flat {
    points: Vec<[i32; 2]>,
    ends: Vec<usize>,
    tags: Vec<u32>,
    ranges: Vec<(Option<u64>, i32, usize, usize)>,
}
impl Flat {
    fn line(&mut self, line: &LineString<i32>) {
        self.points.extend(line.0.iter().map(|p| [p.x, p.y]));
        self.ends.push(self.points.len());
    }
    fn polygon(&mut self, p: &Polygon<i32>) {
        self.line(p.exterior());
        for hole in p.interiors() {
            self.line(hole)
        }
    }
    fn point(&mut self, p: geo_types::Point<i32>) {
        self.points.push([p.x(), p.y()]);
        self.ends.push(self.points.len());
    }
    fn clear(&mut self) {
        self.points.clear();
        self.ends.clear();
        self.tags.clear();
        self.ranges.clear();
    }
    fn tiny(&mut self, b: &[u8]) {
        self.clear();
        let tile = TileRef::parse(b).unwrap();
        for l in &tile.layers {
            for f in &l.features {
                f.visit_tags(l, |k, v| self.tags.extend([k, v])).unwrap();
                f.append_paths(&mut self.points, &mut self.ends).unwrap();
                self.ranges
                    .push((f.id, f.kind as i32, self.tags.len(), self.ends.len()));
            }
        }
    }
    // Give fast-mvt the same output layout without constructing geo-types.
    // This adapter is timed only on tiles checked against both public readers.
    fn fast_commands(&mut self, bytes: &[u8]) {
        self.clear();
        let tile = MvtReaderRef::new(bytes).unwrap();
        for layer in tile.layers() {
            for f in layer.features() {
                self.tags.extend(f.tags());
                let kind = f.geom_type_value().unwrap_or_default();
                let mut words = f.geometry_commands();
                let mut cursor = [0i32; 2];
                let mut start = self.points.len();
                while let Some(command) = words.next() {
                    match command & 7 {
                        1 | 2 => {
                            if command & 7 == 1 && kind != 1 && start < self.points.len() {
                                self.ends.push(self.points.len());
                                start = self.points.len();
                            }
                            for _ in 0..(command >> 3) {
                                for axis in &mut cursor {
                                    let n = words.next().unwrap();
                                    let delta = (n >> 1) as i32 ^ -((n & 1) as i32);
                                    *axis = axis.checked_add(delta).unwrap();
                                }
                                self.points.push(cursor);
                                if kind == 1 {
                                    self.ends.push(self.points.len());
                                    start = self.points.len();
                                }
                            }
                        }
                        7 => self.points.push(self.points[start]),
                        _ => unreachable!(),
                    }
                }
                if start < self.points.len() {
                    self.ends.push(self.points.len());
                }
                self.ranges
                    .push((f.id(), kind, self.tags.len(), self.ends.len()));
            }
        }
    }
    fn fast(&mut self, b: &[u8]) {
        self.clear();
        let tile = MvtReaderRef::new(b).unwrap();
        for l in tile.layers() {
            for f in l.features() {
                self.tags.extend(f.tags());
                match f.geometry().unwrap() {
                    Geometry::Point(p) => self.point(p),
                    Geometry::MultiPoint(ps) => {
                        for p in ps.0 {
                            self.point(p)
                        }
                    }
                    Geometry::LineString(l) => self.line(&l),
                    Geometry::MultiLineString(lines) => {
                        for l in &lines.0 {
                            self.line(l)
                        }
                    }
                    Geometry::Polygon(p) => self.polygon(&p),
                    Geometry::MultiPolygon(ps) => {
                        for p in &ps.0 {
                            self.polygon(p)
                        }
                    }
                    _ => unreachable!(),
                }
                self.ranges.push((
                    f.id(),
                    f.geom_type_value().unwrap_or_default(),
                    self.tags.len(),
                    self.ends.len(),
                ));
            }
        }
    }
}
fn check_layers(bytes: &[u8]) {
    let tiny = TileRef::parse(bytes).unwrap();
    let fast = MvtReaderRef::new(bytes).unwrap();
    assert_eq!(tiny.layers.len(), fast.layer_count());
    for (a, b) in tiny.layers.iter().zip(fast.layers()) {
        assert_eq!(
            (a.name, a.extent, a.version),
            (b.name(), b.extent(), b.version())
        );
        assert_eq!(a.features.len(), b.feature_count());
        assert_eq!(a.keys, b.keys());
        assert_eq!(a.values.len(), b.values().len());
        for (left, right) in a.values.iter().zip(b.values()) {
            match (left, right) {
                (ValueRef::Float(x), MvtValueRef::Float(y)) => assert_eq!(x.to_bits(), y.to_bits()),
                (ValueRef::Double(x), MvtValueRef::Double(y)) => {
                    assert_eq!(x.to_bits(), y.to_bits())
                }
                (ValueRef::String(x), MvtValueRef::String(y)) => assert_eq!(*x, y),
                (ValueRef::Int(x), MvtValueRef::Int(y))
                | (ValueRef::Sint(x), MvtValueRef::SInt(y)) => assert_eq!(*x, y),
                (ValueRef::Uint(x), MvtValueRef::UInt(y)) => assert_eq!(*x, y),
                (ValueRef::Bool(x), MvtValueRef::Bool(y)) => assert_eq!(*x, y),
                (ValueRef::Null, MvtValueRef::Null) => {}
                _ => panic!("dictionary mismatch in {}", a.name),
            }
        }
    }
}

struct Sample {
    bytes: Vec<u8>,
    tile: Tile,
    prost: prost_tile::Tile,
    proto: fast_mvt::proto::Tile,
}
fn main() {
    let mut inputs = Vec::new();
    let mut features = 0;
    let mut points = 0;
    for file in std::env::args_os().skip(1) {
        let bytes = std::fs::read(&file).unwrap();
        let tile = Tile::decode(&bytes).unwrap();
        let prost = prost_tile::Tile::decode(&*bytes).unwrap();
        let proto = MvtReaderRef::new(&bytes).unwrap().to_proto().unwrap();
        let mut buf = vec![];
        encode_into(&tile, &mut buf);
        assert!(buf == prost.encode_to_vec(), "encoding mismatch {file:?}");
        let mut a = Flat::default();
        let mut b = Flat::default();
        check_layers(&bytes);
        a.tiny(&bytes);
        b.fast(&bytes);
        assert!(a == b, "decoded feature mismatch {file:?}");
        b.fast_commands(&bytes);
        assert!(a == b, "command adapter mismatch {file:?}");
        features += a.ranges.len();
        points += a.points.len();
        inputs.push(Sample {
            bytes,
            tile,
            prost,
            proto,
        });
    }
    assert!(!inputs.is_empty(), "pass paths to uncompressed .mvt files");
    println!(
        "{} tiles, {features} features, {points} points",
        inputs.len()
    );
    const NAMES: [&str; 13] = [
        "tiny view",
        "fast view",
        "fast lazy index",
        "prost decode",
        "tiny flat",
        "fast flat",
        "tiny encode",
        "prost encode",
        "buffa encode",
        "tiny lazy index",
        "fast geometry",
        "fast commands flat",
        "tiny decode",
    ];
    let mut flat = Flat::default();
    let mut buf = vec![];
    let mut times = vec![Vec::<f64>::new(); NAMES.len()];
    for round in 0..24 {
        for offset in 0..NAMES.len() {
            let i = (round + offset) % NAMES.len();
            let start = Instant::now();
            for input in &inputs {
                let b = observe(input.bytes.as_slice());
                match i {
                    0 => drop(observe(TileRef::parse(b).unwrap())),
                    1 => drop(observe(MvtReaderRef::new(b).unwrap())),
                    2 => drop(observe(MvtLazyReader::new(b).unwrap())),
                    3 => drop(observe(prost_tile::Tile::decode(b).unwrap())),
                    12 => drop(observe(Tile::decode(b).unwrap())),
                    4 => {
                        flat.tiny(b);
                        observe(&flat);
                    }
                    5 => {
                        flat.fast(b);
                        observe(&flat);
                    }
                    6 => {
                        encode_into(&input.tile, &mut buf);
                        observe(&buf);
                    }
                    7 => {
                        buf.clear();
                        input.prost.encode(&mut buf).unwrap();
                        observe(&buf);
                    }
                    11 => {
                        flat.fast_commands(b);
                        observe(&flat);
                    }
                    10 => {
                        let view = MvtReaderRef::new(b).unwrap();
                        for layer in view.layers() {
                            for feature in layer.features() {
                                drop(observe(feature.geometry().unwrap()));
                            }
                        }
                    }
                    9 => drop(observe(TileRef::index(b).unwrap())),
                    _ => {
                        buf.clear();
                        buffa::Message::encode(&input.proto, &mut buf);
                        observe(&buf);
                    }
                }
            }
            if round >= 4 {
                times[i].push(start.elapsed().as_secs_f64() * 1e6 / inputs.len() as f64)
            }
        }
    }
    for (label, t) in NAMES.iter().zip(&mut times) {
        t.sort_by(f64::total_cmp);
        println!("{label:20} {:8.2} us/tile", (t[9] + t[10]) / 2.);
    }
}
