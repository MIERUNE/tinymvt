//! cargo bench --bench decode -- LAYER TILE.pbf ...
use std::{env, fs, hint::black_box, time::Instant};
use tinymvt::codec::{GeometryBuffer, TileRef};

fn check(data: &[u8]) {
    let tile = tinymvt::vector_tile::Tile::decode(data).unwrap();
    let index = TileRef::index(data).unwrap();
    assert_eq!(index.len(), tile.layers.len());
    for (entry, expected) in index.into_iter().zip(tile.layers) {
        let mut tags = vec![];
        let mut commands = vec![];
        let mut rows = expected.features.iter();
        let actual = entry
            .decode_into(&mut tags, |f, range| {
                let row = rows.next().unwrap();
                assert_eq!((f.id, f.kind as i32), (row.id, row.r#type() as i32));
                f.decode_commands_into(&mut commands)?;
                assert_eq!(commands, row.geometry);
                Ok(range)
            })
            .unwrap();
        assert!(rows.next().is_none());
        assert_eq!(actual.name, expected.name);
        assert_eq!(actual.extent, expected.extent());
        assert_eq!(actual.keys, expected.keys);
        for (range, row) in actual.features.into_iter().zip(expected.features) {
            assert_eq!(tags[range], row.tags);
        }
    }
}
fn main() {
    let mut args = env::args().skip(1).filter(|a| a != "--bench");
    let Some(name) = args.next() else { return };
    let tiles: Vec<_> = args.map(|p| fs::read(p).unwrap()).collect();
    if tiles.is_empty() {
        return;
    }
    for data in &tiles {
        check(data);
    }
    for mode in [
        "tags",
        "commands",
        "paths",
        "flat",
        "class only",
        "class lazy",
    ] {
        let mut commands = vec![];
        let mut tags = vec![];
        let mut buffer = GeometryBuffer::default();
        let mut run = || {
            let mut count = 0;
            for data in &tiles {
                TileRef::visit_layers(black_box(data), |entry| {
                    if entry.name != name {
                        return Ok(());
                    }
                    buffer.clear();
                    if matches!(mode, "class only" | "class lazy") {
                        let keep = |k: &str| k == "class";
                        let row = |id, g: tinymvt::codec::GeometryRef, r| Ok((id, g.kind(), r));
                        let layer = if mode == "class lazy" {
                            entry.decode_selected_lazy_values(&mut tags, keep, row)?
                        } else {
                            entry.decode_selected(&mut tags, keep, row)?
                        };
                        count += layer.features.len();
                        black_box((&tags, layer));
                        return Ok(());
                    }
                    let layer = entry
                        .decode_into(&mut tags, |f, r| {
                            if mode == "flat" {
                                buffer.push(&f.geometry())?;
                            } else if mode == "paths" {
                                black_box(f.decode_paths()?);
                            } else if mode == "commands" {
                                f.decode_commands_into(&mut commands)?;
                                black_box(&commands);
                            }
                            Ok((f.id, f.kind, r))
                        })
                        .unwrap();
                    count += layer.features.len();
                    black_box((&tags, layer, &buffer));
                    Ok(())
                })
                .unwrap();
            }
            count
        };
        let count = run();
        assert!(count > 0, "no features in {name}");
        let mut times = [0.; 11];
        for time in &mut times {
            let now = Instant::now();
            assert_eq!(run(), count);
            *time = now.elapsed().as_secs_f64() * 1e6 / tiles.len() as f64;
        }
        times.sort_by(f64::total_cmp);
        println!("{name} {count} features, {mode}, {:.2} us/tile", times[5]);
    }
}
