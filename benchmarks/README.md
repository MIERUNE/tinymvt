# MVT codec comparison

Run from the repository root with a set of uncompressed MVT v1 or v2 files accepted by both readers.

```sh
cargo run --release --locked --manifest-path benchmarks/Cargo.toml -- tests/fixtures/make_tile.pbf
```

The benchmark reads files once and rotates case order across four warmups and twenty measured passes. Each reported time is the median elapsed time for a whole pass divided by the number of tiles. Run separate commands for different corpora. Use a representative multi-tile corpus for timings. The bundled tiny fixture is a correctness smoke test.

Before timing, the harness checks layer names, extents, versions, dictionary entries, feature IDs, types, tag indices, coordinates and path boundaries against fast-mvt. It decodes every input with tinymvt and prost, and checks that the tinymvt encoder writes the same bytes as prost. The two readers can reject different malformed inputs. The harness stops on errors.

| Case | Work included |
| --- | --- |
| lazy index | Locate layers by name. tinymvt stops at the first name per layer. fast-mvt 0.8.1 looks for the last name. |
| view | Parse dictionaries and feature metadata. The readers differ in their validation of packed fields. |
| tiny decode, prost decode | Build the complete owned MVT model, including integer command streams. The prost types are the generated ones kept for the reference tests. |
| flat | Produce the same flat coordinate, path boundary, tag and feature buffers. fast-mvt creates geo-types geometries first. tinymvt appends directly. |
| fast commands flat | Read tags and geometry commands via fast-mvt and expand them directly into the same flat buffers. This benchmark adapter assumes the command sequences were checked before timing and skips tag bounds checks. |
| fast geometry | Decode each geometry with fast-mvt and drop it immediately, without flattening or collecting tags. |
| encode | Write prebuilt protobuf models to a reusable byte buffer using tinymvt, prost or Buffa. Buffa uses the proto type exposed by fast-mvt. Dictionary construction and geometry command generation are excluded. |

The benchmark is a separate Cargo project so its dependencies stay out of the library.
