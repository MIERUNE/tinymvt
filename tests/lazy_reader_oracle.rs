//! Compare the borrowed reader with the owned decoder on random, structured
//! and corrupted tiles. The owned decoder follows prost (see `prost_oracle`),
//! and coordinates are checked against a direct expansion of the commands.
//! Every geometry API must agree with that expansion, and failures must leave
//! reusable buffers unchanged.
use tinymvt::codec::{GeometryBuffer, GeometryRef, GeometryType, TileRef, ValueRef};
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
}

fn zigzag(v: i64) -> u32 {
    ((v << 1) ^ (v >> 63)) as u32
}

// Mostly one-byte deltas, sometimes wide ones that approach the i32 limits.
fn delta(r: &mut Rng) -> u32 {
    match r.below(10) {
        0 => zigzag(i64::from(r.next() as i32)),
        1 => zigzag(r.below(20000) as i64 - 10000),
        _ => zigzag(r.below(120) as i64 - 60),
    }
}

/// A valid command sequence most of the time, with occasional defects.
fn commands(r: &mut Rng, kind: i32) -> Vec<u32> {
    let mut c = Vec::new();
    let parts = 1 + r.below(3);
    for _ in 0..parts {
        match kind {
            1 => {
                let n = 1 + r.below(3) as u32;
                c.push(n << 3 | 1);
                for _ in 0..2 * n {
                    c.push(delta(r));
                }
            }
            _ => {
                c.extend([9, delta(r), delta(r)]);
                let n = r.below(6) as u32 + if kind == 3 { 2 } else { 1 };
                c.push(n << 3 | 2);
                for _ in 0..2 * n {
                    c.push(delta(r));
                }
                if kind == 3 {
                    c.push(15);
                }
            }
        }
    }
    if r.chance(8) && !c.is_empty() {
        // Change a count, drop a word or append a stray command.
        match r.below(3) {
            0 => {
                let i = r.below(c.len() as u64) as usize;
                c[i] = c[i].wrapping_add(8);
            }
            1 => {
                c.pop();
            }
            _ => c.push([7, 15, 9, 10, 0][r.below(5) as usize]),
        }
    }
    c
}

fn text(r: &mut Rng) -> String {
    const PARTS: [&str; 5] = ["a", "class", "é", "東京", "name"];
    (0..1 + r.below(3))
        .map(|_| PARTS[r.below(5) as usize])
        .collect()
}

fn value(r: &mut Rng) -> tile::Value {
    let mut v = tile::Value::default();
    match r.below(7) {
        0 => v.string_value = Some(text(r)),
        1 => v.float_value = Some(r.below(1000) as f32 / 8.0),
        2 => v.double_value = Some(r.below(1 << 40) as f64 / 3.0),
        3 => v.int_value = Some(r.next() as i64 >> r.below(64)),
        4 => v.uint_value = Some(r.next() >> r.below(64)),
        5 => v.sint_value = Some(r.next() as i64 >> r.below(64)),
        _ => v.bool_value = Some(r.chance(2)),
    }
    v
}

fn random_tile(r: &mut Rng) -> Tile {
    let layers = (0..1 + r.below(3))
        .map(|i| {
            let keys: Vec<String> = (0..1 + r.below(5))
                .map(|j| format!("{}{j}", text(r)))
                .collect();
            // More than 128 values exercises two-byte value indices.
            let n_values = if r.chance(4) {
                130 + r.below(40)
            } else {
                1 + r.below(6)
            };
            let values: Vec<tile::Value> = (0..n_values).map(|_| value(r)).collect();
            let features = (0..r.below(10))
                .map(|_| {
                    let kind = [1, 2, 3, 1, 2, 3, 0][r.below(7) as usize];
                    let mut tags = Vec::new();
                    for _ in 0..r.below(4) {
                        tags.push(r.below(keys.len() as u64) as u32);
                        tags.push(r.below(values.len() as u64) as u32);
                    }
                    if r.chance(30) {
                        tags.push(keys.len() as u32); // out of range
                        tags.push(0);
                    }
                    tile::Feature {
                        id: r.chance(2).then(|| r.next() >> r.below(64)),
                        tags,
                        r#type: (kind != 0 || r.chance(2)).then_some(kind),
                        geometry: commands(r, kind),
                    }
                })
                .collect();
            tile::Layer {
                version: [2, 2, 2, 1][r.below(4) as usize],
                name: format!("layer{i}"),
                features,
                keys,
                values,
                extent: [None, Some(4096), Some(512)][r.below(3) as usize],
            }
        })
        .collect();
    Tile { layers }
}

/// Direct expansion of MVT commands: one path per point, one MoveTo per
/// line or ring, at least two LineTos and a ClosePath for each ring.
fn reference_paths(kind: GeometryType, words: &[u32]) -> Option<Vec<Vec<[i32; 2]>>> {
    if words.is_empty() || kind == GeometryType::Unknown {
        return None;
    }
    let mut it = words.iter().copied();
    let mut cursor = [0i32; 2];
    let mut point = |it: &mut dyn Iterator<Item = u32>| -> Option<[i32; 2]> {
        let mut d = || it.next().map(|n| (n >> 1) as i32 ^ -((n & 1) as i32));
        let (dx, dy) = (d()?, d()?);
        cursor = [cursor[0].checked_add(dx)?, cursor[1].checked_add(dy)?];
        Some(cursor)
    };
    let mut paths = Vec::new();
    while let Some(header) = it.next() {
        if header & 7 != 1 || header >> 3 == 0 {
            return None;
        }
        if kind == GeometryType::Point {
            for _ in 0..header >> 3 {
                paths.push(vec![point(&mut it)?]);
            }
            continue;
        }
        if header != 9 {
            return None;
        }
        let first = point(&mut it)?;
        let line = it.next()?;
        let polygon = kind == GeometryType::Polygon;
        let n = line >> 3;
        if line & 7 != 2 || n < 1 + u32::from(polygon) {
            return None;
        }
        let mut path = vec![first];
        for _ in 0..n {
            path.push(point(&mut it)?);
        }
        if polygon {
            if it.next()? != 15 {
                return None;
            }
            path.push(first);
        }
        paths.push(path);
    }
    Some(paths)
}

/// Strict packed varints: no value above u32 and no truncated tail.
fn unpack(bytes: &[u8]) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let (mut v, mut shift) = (0u64, 0);
        loop {
            let b = *bytes.get(i)?;
            i += 1;
            if shift == 63 && b > 1 {
                return None;
            }
            v |= u64::from(b & 127) << shift;
            if b < 128 {
                break;
            }
            shift += 7;
            if shift > 63 {
                return None;
            }
        }
        out.push(u32::try_from(v).ok()?);
    }
    Some(out)
}

fn kind_of(t: Option<i32>) -> Option<GeometryType> {
    Some(match t.unwrap_or(0) {
        0 => GeometryType::Unknown,
        1 => GeometryType::Point,
        2 => GeometryType::LineString,
        3 => GeometryType::Polygon,
        _ => return None,
    })
}

fn same_value(owned: &tile::Value, borrowed: ValueRef) -> bool {
    let set = [
        owned.string_value.is_some(),
        owned.float_value.is_some(),
        owned.double_value.is_some(),
        owned.int_value.is_some(),
        owned.uint_value.is_some(),
        owned.sint_value.is_some(),
        owned.bool_value.is_some(),
    ];
    match set.iter().filter(|s| **s).count() {
        0 => borrowed == ValueRef::Null,
        // With several fields the reader keeps the last on the wire,
        // which the owned message does not record.
        1 => match borrowed {
            ValueRef::String(s) => owned.string_value.as_deref() == Some(s),
            ValueRef::Float(x) => owned.float_value.map(f32::to_bits) == Some(x.to_bits()),
            ValueRef::Double(x) => owned.double_value.map(f64::to_bits) == Some(x.to_bits()),
            ValueRef::Int(x) => owned.int_value == Some(x),
            ValueRef::Uint(x) => owned.uint_value == Some(x),
            ValueRef::Sint(x) => owned.sint_value == Some(x),
            ValueRef::Bool(x) => owned.bool_value == Some(x),
            ValueRef::Null => false,
        },
        _ => true,
    }
}

/// Every geometry API against the reference expansion of the packed bytes.
fn check_geometry(kind: GeometryType, packed: &[u8], owned_words: Option<&[u32]>) {
    let words = unpack(packed);
    if let (Some(words), Some(owned)) = (&words, owned_words) {
        assert_eq!(words, owned, "joined command fragments");
    }
    let expected = words.as_deref().and_then(|w| reference_paths(kind, w));
    let g = GeometryRef::from_packed(kind, packed);

    assert_eq!(
        g.decode_paths().ok(),
        expected,
        "decode_paths {kind:?} {packed:?}"
    );
    assert_eq!(kind.decode_paths(packed).ok(), expected);

    // Reused buffers keep earlier content and are restored on failure.
    let (mut points, mut ends) = (vec![[7, 7]], vec![1usize]);
    let ok = g.append_paths(&mut points, &mut ends).is_ok();
    assert_eq!(ok, expected.is_some());
    let flat = |paths: &[Vec<[i32; 2]>]| paths.concat();
    match &expected {
        Some(p) => {
            assert_eq!(points[1..], flat(p));
            let mut end = 1;
            let lens: Vec<usize> = p
                .iter()
                .map(|q| {
                    end += q.len();
                    end
                })
                .collect();
            assert_eq!(ends[1..], lens);
        }
        None => assert_eq!(
            (points.as_slice(), ends.as_slice()),
            (&[[7, 7]][..], &[1][..])
        ),
    }

    let (mut points, mut offsets) = (vec![[1, 2]], vec![0u32, 1]);
    assert_eq!(
        g.append_paths_with_offsets(&mut points, &mut offsets)
            .is_ok(),
        expected.is_some()
    );
    if expected.is_none() {
        assert_eq!((points.len(), offsets.len()), (1, 2));
    } else {
        let view: Vec<Vec<[i32; 2]>> = offsets[1..]
            .windows(2)
            .map(|w| points[w[0] as usize..w[1] as usize].to_vec())
            .collect();
        assert_eq!(Some(view), expected);
    }

    let (mut mapped, mut ends) = (vec![0i64], vec![1u32]);
    let mut calls = 0;
    let r = g.append_paths_with_transform(&mut mapped, &mut ends, |[x, y]| {
        calls += 1;
        i64::from(x) * 3 + i64::from(y)
    });
    assert_eq!(r.is_ok(), expected.is_some());
    if let Some(p) = &expected {
        let want: Vec<i64> = flat(p)
            .iter()
            .map(|[x, y]| i64::from(*x) * 3 + i64::from(*y))
            .collect();
        assert_eq!(mapped[1..], want);
        assert_eq!(calls, want.len());
    } else {
        assert_eq!((mapped.len(), ends.len()), (1, 1));
    }

    match (g.decode_compact(), &expected) {
        (Ok(c), Some(p)) => {
            let all = flat(p);
            assert_eq!(&*c.points, all.as_slice());
            let min = [0, 1].map(|a| all.iter().map(|q| q[a]).min().unwrap());
            let max = [0, 1].map(|a| all.iter().map(|q| q[a]).max().unwrap());
            assert_eq!((c.min, c.max), (min, max));
            if p.len() == 1 {
                assert!(c.offsets.is_empty());
            } else {
                let view: Vec<Vec<[i32; 2]>> = c
                    .offsets
                    .windows(2)
                    .map(|w| c.points[w[0] as usize..w[1] as usize].to_vec())
                    .collect();
                assert_eq!(&view, p);
            }
        }
        (Err(_), None) => {}
        (c, e) => panic!("decode_compact {c:?} vs {e:?}"),
    }

    let single = matches!(&expected, Some(p) if kind == GeometryType::Point && p.len() == 1)
        .then(|| expected.as_ref().unwrap()[0][0]);
    assert_eq!(g.single_point(), single, "single_point {packed:?}");

    let mut buffer = GeometryBuffer::default();
    buffer
        .push(&GeometryRef::from_packed(GeometryType::Point, &[9, 2, 2]))
        .unwrap();
    assert_eq!(buffer.push(&g).is_ok(), expected.is_some());
    assert_eq!(buffer.len(), 1 + usize::from(expected.is_some()));
    if let Some(p) = &expected {
        let got: Vec<Vec<[i32; 2]>> = buffer.get(1).unwrap().map(<[_]>::to_vec).collect();
        assert_eq!(&got, p);
    }
    assert_eq!(buffer.get(0).unwrap().collect::<Vec<_>>(), [&[[1, 1]][..]]);
}

/// The borrowed reader against the owned decoder. Returns whether it accepted the tile.
fn check(bytes: &[u8], keep_seed: u64) -> bool {
    let owned = Tile::decode(bytes);
    let mut tags = Vec::new();
    let mut layers = Vec::new();
    let strict = TileRef::visit_layers(bytes, |entry| {
        let layer = entry.decode_into(&mut tags, |f, range| Ok((f, range)))?;
        layers.push((layer, tags.clone()));
        Ok(())
    });
    if strict.is_err() {
        // The lazy and partial readers must not panic either.
        let _ = TileRef::parse(bytes);
        let _ = TileRef::visit_layers(bytes, |entry| {
            let _ = entry.decode_selected_lazy_values(
                &mut tags,
                |_| true,
                |_, g, _| Ok(g.decode_paths()),
            );
            Ok(())
        });
        return false;
    }
    // Anything the borrowed reader accepts is a well-formed protobuf message.
    let owned = match owned {
        Ok(owned) => owned,
        Err(e) => {
            // Packed geometry is kept as bytes, so a broken varint inside it
            // only surfaces when the geometry is read.
            let mut broken = false;
            for (layer, _) in &layers {
                for (f, _) in &layer.features {
                    broken |= unpack(f.packed_commands()).is_none();
                    check_geometry(f.kind, f.packed_commands(), None);
                }
            }
            assert!(
                broken,
                "borrowed reader accepted a tile the owned decoder rejects: {e:?} {bytes:?}"
            );
            return true;
        }
    };
    assert_eq!(owned.layers.len(), layers.len());
    let parsed = TileRef::parse(bytes).expect("parse accepts what decode_into accepts");
    assert_eq!(parsed.layers.len(), layers.len());

    let mut r = Rng(keep_seed | 1);
    let mut lazy_layers = Vec::new();
    TileRef::visit_layers(bytes, |entry| {
        let keep: Vec<bool> = (0..64).map(|_| r.chance(2)).collect();
        let mut i = 0;
        let mut strict_tags = Vec::new();
        let strict = entry.decode_selected(
            &mut strict_tags,
            |_| {
                i += 1;
                keep[(i - 1) % 64]
            },
            |id, _, range| Ok((id, range)),
        )?;
        let mut i = 0;
        let mut lazy_tags = Vec::new();
        let lazy = entry.decode_selected_lazy_values(
            &mut lazy_tags,
            |_| {
                i += 1;
                keep[(i - 1) % 64]
            },
            |id, _, range| Ok((id, range)),
        )?;
        assert_eq!(
            (&strict.keys, &strict.values, &strict.features),
            (&lazy.keys, &lazy.values, &lazy.features)
        );
        assert_eq!(strict_tags, lazy_tags);
        lazy_layers.push((keep, strict, strict_tags));
        Ok(())
    })
    .expect("selection accepts what decode_into accepts");

    for (((layer, tags), o), (keep, selected, selected_tags)) in
        layers.iter().zip(&owned.layers).zip(&lazy_layers)
    {
        assert_eq!(
            (layer.name, layer.version, layer.extent),
            (o.name.as_str(), o.version, o.extent())
        );
        assert_eq!(layer.keys, o.keys);
        assert_eq!(layer.values.len(), o.values.len());
        for (b, ov) in layer.values.iter().zip(&o.values) {
            assert!(same_value(ov, *b), "{ov:?} {b:?}");
        }
        assert_eq!(layer.features.len(), o.features.len());

        // Selection keeps chosen keys in dictionary order and values in first use order.
        let kept_keys: Vec<&str> = layer
            .keys
            .iter()
            .enumerate()
            .filter(|(i, _)| keep[i % 64])
            .map(|(_, k)| *k)
            .collect();
        assert_eq!(selected.keys, kept_keys);
        let mut value_slot = std::collections::HashMap::new();
        let mut expected_tags = Vec::new();
        for ((_, range), (_, sel_range)) in layer.features.iter().zip(&selected.features) {
            let start = expected_tags.len();
            for &[k, v] in tags[range.clone()].as_chunks::<2>().0 {
                let (k, v) = (k as usize, v as usize);
                if !keep[k % 64] {
                    continue;
                }
                let key = kept_keys
                    .iter()
                    .position(|kk| *kk == layer.keys[k])
                    .unwrap();
                let n = value_slot.len();
                let slot = *value_slot.entry(v).or_insert(n);
                if slot == n {
                    assert_eq!(selected.values[slot], layer.values[v]);
                }
                expected_tags.extend([key as u32, slot as u32]);
            }
            assert_eq!(*sel_range, start..expected_tags.len());
        }
        assert_eq!(*selected_tags, expected_tags);
        assert_eq!(selected.values.len(), value_slot.len());

        let parsed_layer = parsed
            .layers
            .iter()
            .find(|l| std::ptr::eq(l.name, layer.name))
            .unwrap();
        for (((f, range), of), parsed_f) in layer
            .features
            .iter()
            .zip(&o.features)
            .zip(&parsed_layer.features)
        {
            assert_eq!(f.id, of.id);
            assert_eq!(Some(f.kind), kind_of(of.r#type));
            assert_eq!(tags[range.clone()], of.tags[..], "tags");
            let mut visited = Vec::new();
            parsed_f
                .visit_tags(parsed_layer, |k, v| visited.extend([k, v]))
                .unwrap();
            assert_eq!(visited, of.tags);
            assert_eq!(f.packed_commands(), parsed_f.packed_commands());
            check_geometry(f.kind, f.packed_commands(), Some(&of.geometry));
        }
    }
    true
}

fn mutate(r: &mut Rng, bytes: &mut Vec<u8>) {
    if bytes.is_empty() {
        return;
    }
    match r.below(4) {
        0 => bytes.truncate(r.below(bytes.len() as u64) as usize),
        1 => {
            for _ in 0..1 + r.below(3) {
                let i = r.below(bytes.len() as u64) as usize;
                bytes[i] ^= 1 << r.below(8);
            }
        }
        2 => {
            let at = r.below(bytes.len() as u64 + 1) as usize;
            let junk: Vec<u8> = (0..1 + r.below(6)).map(|_| r.next() as u8).collect();
            bytes.splice(at..at, junk);
        }
        _ => {
            let i = r.below(bytes.len() as u64) as usize;
            bytes[i] = [0, 0x7f, 0x80, 0xff][r.below(4) as usize];
        }
    }
}

#[test]
fn borrowed_reader_matches_owned_decoder_on_random_tiles() {
    let mut r = Rng(0x0123_4567_89ab_cdef);
    let mut accepted = 0;
    for i in 0..3000 {
        let bytes = random_tile(&mut r).encode_to_vec();
        accepted += usize::from(check(&bytes, i));
    }
    assert!(accepted > 1000, "{accepted}");
}

#[test]
fn borrowed_reader_matches_owned_decoder_on_corrupted_tiles() {
    let mut r = Rng(0xfeed_face_cafe_beef);
    let (mut accepted, mut rejected) = (0, 0);
    for i in 0..6000 {
        let mut bytes = random_tile(&mut r).encode_to_vec();
        for _ in 0..1 + r.below(2) {
            mutate(&mut r, &mut bytes);
        }
        if check(&bytes, i) {
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    assert!(accepted > 500 && rejected > 500, "{accepted} {rejected}");
}

// Repeated, split and reordered fields that the encoder never writes.
#[test]
fn borrowed_reader_joins_split_fields_like_the_owned_decoder() {
    fn varint(out: &mut Vec<u8>, mut n: u64) {
        while n >= 128 {
            out.push(n as u8 | 128);
            n >>= 7;
        }
        out.push(n as u8);
    }
    fn message(out: &mut Vec<u8>, key: u64, body: &[u8]) {
        varint(out, key);
        varint(out, body.len() as u64);
        out.extend_from_slice(body);
    }
    let mut r = Rng(42);
    let mut accepted = 0;
    for _ in 0..500 {
        let kind = 1 + r.below(3) as u32;
        let words = commands(&mut r, kind as i32);
        let tag_words: Vec<u32> = (0..r.below(3))
            .flat_map(|_| [r.below(2) as u32, 0])
            .collect();
        let mut feature = Vec::new();
        // Type after the geometry, geometry split into packed and unpacked runs.
        let mut rest = &words[..];
        while !rest.is_empty() {
            let n = 1 + r.below(rest.len() as u64) as usize;
            let (head, tail) = rest.split_at(n);
            if r.chance(2) {
                let mut body = Vec::new();
                head.iter().for_each(|w| varint(&mut body, u64::from(*w)));
                message(&mut feature, 34, &body);
            } else {
                for w in head {
                    varint(&mut feature, 32);
                    varint(&mut feature, u64::from(*w));
                }
            }
            if r.chance(3) {
                let mut body = Vec::new();
                tag_words
                    .iter()
                    .for_each(|w| varint(&mut body, u64::from(*w)));
                message(&mut feature, 18, &body);
            }
            rest = tail;
        }
        varint(&mut feature, 24);
        varint(&mut feature, u64::from(kind));
        let mut layer = Vec::new();
        message(&mut layer, 10, b"l");
        message(&mut layer, 18, &feature);
        message(&mut layer, 26, b"k0");
        message(&mut layer, 26, b"k1");
        message(&mut layer, 34, &[10, 1, b'x']);
        let mut tile = Vec::new();
        message(&mut tile, 26, &layer);
        accepted += usize::from(check(&tile, 7));
    }
    assert_eq!(accepted, 500);
}

// Boundaries the random generator rarely reaches.
#[test]
fn geometry_edge_cases_match_the_reference() {
    fn pack(words: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        for &w in words {
            let mut n = w;
            while n >= 128 {
                out.push(n as u8 | 128);
                n >>= 7;
            }
            out.push(n as u8);
        }
        out
    }
    let z = |v: i64| zigzag(v);
    let max = i64::from(i32::MAX);
    let min = i64::from(i32::MIN);
    let cases: Vec<Vec<u32>> = vec![
        // One LineTo is a line but not a ring.
        vec![9, 2, 2, 10, 2, 2, 15],
        vec![9, 2, 2, 10, 2, 2],
        vec![9, 2, 2, 18, 2, 2, 2, 2, 15],
        // Overflow on either vertex of the two-vertex fast path, and cancelling deltas.
        vec![9, z(max - 1), 0, 18, 2, 0, 2, 0],
        vec![9, z(max - 1), 0, 18, 0, 0, 2, 0],
        vec![9, z(max), 0, 18, 2, 0, z(-2), 0],
        vec![9, 0, z(min + 1), 18, 0, 1, 0, 1],
        vec![9, z(max), z(max), 18, 1, 1, 0, 0],
        vec![9, z(max), 0, 26, 0, 0, 0, 0, 2, 0],
        vec![9, z(max), 0, 26, 0, 0, 0, 0, 2, 0, 15],
        // Point overflow and counts.
        vec![17, z(max), 0, 2, 0],
        vec![25, z(min), 0, 1, 0, 0, 0],
        vec![1],
        vec![9],
        vec![9, 0, 0, 0],
        // Count beyond the remaining words, and empty LineTo.
        vec![9, 0, 0, 1 << 28 | 2, 0, 0],
        vec![9, 0, 0, 2],
        vec![9, 0, 0, 10, 0, 0, 15, 15],
        vec![9, 0, 0, 10, 0, 0, 7],
    ];
    for words in &cases {
        let packed = pack(words);
        for kind in [
            GeometryType::Point,
            GeometryType::LineString,
            GeometryType::Polygon,
            GeometryType::Unknown,
        ] {
            check_geometry(kind, &packed, Some(words));
        }
    }
}

/// Real tiles from a directory: `TINYMVT_TILES=dir cargo test -- --ignored`.
/// Gzip-compressed tiles must be decompressed first.
#[test]
#[ignore]
fn borrowed_reader_matches_owned_decoder_on_tiles_from_disk() {
    let dir = std::env::var("TINYMVT_TILES").expect("TINYMVT_TILES");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        assert!(check(&bytes, count), "{}", path.display());
        count += 1;
    }
    assert!(count > 0);
}
