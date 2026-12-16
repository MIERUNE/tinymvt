//! Compare the dependency-free encoder and decoder with prost on random tiles,
//! alternative wire forms and corrupted input.
mod support;

use support::{reference_decode, reference_encode};
use tinymvt::vector_tile::{Tile, tile};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    // Spread over all varint widths.
    fn wide(&mut self) -> u64 {
        self.next() >> self.below(64)
    }
}

fn text(r: &mut Rng) -> String {
    const PARTS: [&str; 6] = ["", "a", "name", "é", "東京", "\u{1F5FA}"];
    (0..r.below(4))
        .map(|_| PARTS[r.below(6) as usize])
        .collect::<Vec<_>>()
        .join("")
        + &"x".repeat(if r.chance(20) { 200 } else { 0 })
}

fn value(r: &mut Rng) -> tile::Value {
    let mut v = tile::Value::default();
    // Usually one field, sometimes none or several.
    for _ in 0..[1, 1, 1, 0, 2][r.below(5) as usize] {
        match r.below(7) {
            0 => v.string_value = Some(text(r)),
            1 => {
                v.float_value = Some(
                    f32::from_bits(r.next() as u32 & 0x7f7f_ffff)
                        * if r.chance(2) { -1. } else { 1. },
                )
            }
            2 => v.double_value = Some(r.next() as f64 / 7.0 - 1e17),
            3 => v.int_value = Some(r.wide() as i64 * if r.chance(2) { -1 } else { 1 }),
            4 => v.uint_value = Some(r.wide()),
            5 => v.sint_value = Some(r.wide() as i64 * if r.chance(2) { -1 } else { 1 }),
            _ => v.bool_value = Some(r.chance(2)),
        }
    }
    v
}

fn random_tile(r: &mut Rng) -> Tile {
    let layers = (0..r.below(4))
        .map(|i| {
            let keys: Vec<String> = (0..r.below(6)).map(|_| text(r)).collect();
            let values: Vec<tile::Value> = (0..r.below(6)).map(|_| value(r)).collect();
            let features = (0..r.below(8))
                .map(|_| tile::Feature {
                    id: r.chance(2).then(|| r.wide()),
                    tags: (0..r.below(6) * 2).map(|_| r.wide() as u32).collect(),
                    r#type: if r.chance(3) {
                        None
                    } else {
                        Some([0, 1, 2, 3, -1, 200][r.below(6) as usize])
                    },
                    geometry: (0..r.below(40)).map(|_| r.wide() as u32).collect(),
                })
                .collect();
            tile::Layer {
                version: [1, 2, 0, 300][r.below(4) as usize],
                name: if r.chance(5) {
                    String::new()
                } else {
                    format!("layer{i}")
                },
                features,
                keys,
                values,
                extent: [None, Some(4096), Some(512), Some(1 << 20)][r.below(4) as usize],
            }
        })
        .collect();
    Tile { layers }
}

#[test]
fn encoder_writes_the_same_bytes_as_prost() {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let mut out = Vec::new();
    for _ in 0..4000 {
        let tile = random_tile(&mut r);
        let expected = reference_encode(&tile);
        assert_eq!(tile.encode_to_vec(), expected, "{tile:?}");
        tinymvt::codec::encode_into(&tile, &mut out);
        assert_eq!(out, expected);
    }
}

#[test]
fn decoder_reads_what_prost_reads() {
    let mut r = Rng(0x2545_f491_4f6c_dd1d);
    for _ in 0..4000 {
        let tile = random_tile(&mut r);
        let bytes = reference_encode(&tile);
        assert_eq!(
            Tile::decode(&bytes).ok(),
            reference_decode(&bytes),
            "{tile:?}"
        );
        assert_eq!(Tile::decode(&bytes).unwrap(), tile);
    }
}

// Unpacked repeated numbers, repeated scalars, unknown fields of every wire
// type, groups and a layer without a version.
#[test]
fn decoder_accepts_the_same_wire_variants_as_prost() {
    fn varint(out: &mut Vec<u8>, mut n: u64) {
        while n >= 128 {
            out.push(n as u8 | 128);
            n >>= 7;
        }
        out.push(n as u8);
    }
    fn field(out: &mut Vec<u8>, number: u64, wire: u64) {
        varint(out, number << 3 | wire)
    }
    fn message(out: &mut Vec<u8>, number: u64, body: &[u8]) {
        field(out, number, 2);
        varint(out, body.len() as u64);
        out.extend_from_slice(body);
    }
    let mut feature = Vec::new();
    for (n, v) in [(1, 5), (1, 7), (2, 0), (2, 1), (3, 2), (4, 9), (4, 50)] {
        field(&mut feature, n, 0); // unpacked tags and geometry, repeated id
        varint(&mut feature, v);
    }
    message(&mut feature, 4, &[3, 4]); // a packed run after unpacked ones
    field(&mut feature, 9, 1); // unknown fixed64
    feature.extend_from_slice(&[0; 8]);
    field(&mut feature, 10, 5); // unknown fixed32
    feature.extend_from_slice(&[0; 4]);
    field(&mut feature, 11, 3); // unknown group with a nested group
    field(&mut feature, 12, 0);
    varint(&mut feature, 1);
    field(&mut feature, 13, 3);
    field(&mut feature, 13, 4);
    field(&mut feature, 11, 4);
    let mut value = Vec::new();
    message(&mut value, 1, b"first");
    message(&mut value, 1, b"second");
    field(&mut value, 7, 0);
    varint(&mut value, 2);
    let mut layer = Vec::new();
    message(&mut layer, 1, b"roads");
    message(&mut layer, 2, &feature);
    message(&mut layer, 3, b"class");
    message(&mut layer, 4, &value);
    field(&mut layer, 20, 0);
    varint(&mut layer, 1);
    let mut tile_bytes = Vec::new();
    message(&mut tile_bytes, 3, &layer);
    message(&mut tile_bytes, 7, b"unknown layer-sized field");

    let ours = Tile::decode(&tile_bytes).unwrap();
    assert_eq!(Some(ours.clone()), reference_decode(&tile_bytes));
    let f = &ours.layers[0].features[0];
    assert_eq!(
        (f.id, &f.tags[..], &f.geometry[..]),
        (Some(7), &[0, 1][..], &[9, 50, 3, 4][..])
    );
    assert_eq!(ours.layers[0].version, 1);
    assert_eq!(ours.layers[0].values[0].string_value(), "second");

    // Groups must close with their own field number.
    let mut bad = Vec::new();
    field(&mut bad, 11, 3);
    field(&mut bad, 12, 4);
    assert!(Tile::decode(&bad).is_err() && reference_decode(&bad).is_none());
}

// Truncations, byte flips and spliced garbage: accept and reject exactly where prost does.
#[test]
fn decoder_rejects_what_prost_rejects() {
    let mut r = Rng(0x5851_f42d_4c95_7f2d);
    let (mut accepted, mut rejected) = (0, 0);
    for _ in 0..6000 {
        let mut bytes = reference_encode(&random_tile(&mut r));
        match r.below(4) {
            0 if !bytes.is_empty() => bytes.truncate(r.below(bytes.len() as u64) as usize),
            1 if !bytes.is_empty() => {
                for _ in 0..1 + r.below(3) {
                    let i = r.below(bytes.len() as u64) as usize;
                    bytes[i] ^= 1 << r.below(8);
                }
            }
            2 => {
                let at = r.below(bytes.len() as u64 + 1) as usize;
                let junk: Vec<u8> = (0..1 + r.below(12)).map(|_| r.next() as u8).collect();
                bytes.splice(at..at, junk);
            }
            _ => {}
        }
        let ours = Tile::decode(&bytes);
        let reference = reference_decode(&bytes);
        assert_eq!(ours.is_ok(), reference.is_some(), "{bytes:?} {ours:?}");
        if let (Ok(ours), Some(reference)) = (ours, reference) {
            // NaN from flipped float bits compares unequal; compare the encoding instead.
            assert_eq!(ours.encode_to_vec(), reference_encode(&reference));
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    assert!(accepted > 1000 && rejected > 1000, "{accepted} {rejected}");
}
