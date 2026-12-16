//! Geometry encoding and decoding for MVT command words.

const GEOM_COMMAND_MOVE_TO: u32 = 1;
const GEOM_COMMAND_LINE_TO: u32 = 2;
const GEOM_COMMAND_CLOSE_PATH: u32 = 7;

const GEOM_COMMAND_MOVE_TO_WITH_COUNT1: u32 = 1 << 3 | GEOM_COMMAND_MOVE_TO;
const GEOM_COMMAND_CLOSE_PATH_WITH_COUNT1: u32 = 1 << 3 | GEOM_COMMAND_CLOSE_PATH;

use crate::codec::{Error, GeometryType};

/// Command buffer for one feature. Use [`Self::clear`] between features.
/// Failed additions leave both the cursor and previous commands unchanged.
#[derive(Default)]
pub struct GeometryEncoder {
    buf: Vec<u32>,
    cursor: [i32; 2],
}

impl GeometryEncoder {
    pub fn new() -> Self {
        Self::default()
    }
    /// Reserve space for command words, including coordinate deltas.
    pub fn with_capacity(words: usize) -> Self {
        Self {
            buf: Vec::with_capacity(words),
            cursor: [0; 2],
        }
    }
    /// Reset the feature cursor and reuse the allocation.
    pub fn clear(&mut self) {
        self.buf.clear();
        self.cursor = [0; 2];
    }
    /// Borrow the command words until the next edit.
    pub fn as_slice(&self) -> &[u32] {
        &self.buf
    }
    pub fn into_vec(self) -> Vec<u32> {
        self.buf
    }

    /// Append a group of points, preserving coincident points. An empty group is ignored.
    pub fn add_points(&mut self, points: impl IntoIterator<Item = [i32; 2]>) -> Result<(), Error> {
        self.add(GeometryType::Point, points)
    }
    /// Append a line, repeating its sole vertex if simplification collapsed it.
    pub fn add_line_string(
        &mut self,
        points: impl IntoIterator<Item = [i32; 2]>,
    ) -> Result<(), Error> {
        self.add(GeometryType::LineString, points)
    }
    /// Append a ring, accepting either open or closed input. Nonempty rings
    /// require at least three vertices after removing adjacent duplicates and
    /// the closing vertex. Winding and topology are the caller's responsibility.
    pub fn add_ring(&mut self, points: impl IntoIterator<Item = [i32; 2]>) -> Result<(), Error> {
        self.add(GeometryType::Polygon, points)
    }
    fn add(
        &mut self,
        kind: GeometryType,
        points: impl IntoIterator<Item = [i32; 2]>,
    ) -> Result<(), Error> {
        let start = self.buf.len();
        match encode_path(&mut self.buf, self.cursor, kind, points) {
            Ok(next) => {
                self.cursor = next;
                Ok(())
            }
            Err(err) => {
                self.buf.truncate(start);
                Err(err)
            }
        }
    }
}

// A count is known only after duplicate removal. Word and byte buffers
// backfill that command in their respective representations.
pub(crate) trait Commands {
    fn position(&self) -> usize;
    fn word(&mut self, word: u32);
    fn set_command(&mut self, pos: usize, command: u32);
}
impl Commands for Vec<u32> {
    fn position(&self) -> usize {
        self.len()
    }
    fn word(&mut self, v: u32) {
        self.push(v)
    }
    fn set_command(&mut self, pos: usize, v: u32) {
        self[pos] = v;
    }
}

pub(crate) fn encode_path(
    out: &mut impl Commands,
    mut cursor: [i32; 2],
    kind: GeometryType,
    points: impl IntoIterator<Item = [i32; 2]>,
) -> Result<[i32; 2], Error> {
    let mut iter = points.into_iter();
    let Some(first) = iter.next() else {
        return Ok(cursor);
    };
    let is_points = kind == GeometryType::Point;
    let ring = kind == GeometryType::Polygon;
    let mut pos = out.position();
    out.word(GEOM_COMMAND_MOVE_TO_WITH_COUNT1);
    delta(out, cursor, first)?;
    cursor = first;
    let mut count = u32::from(is_points);
    if !is_points {
        pos = out.position();
        out.word(GEOM_COMMAND_LINE_TO);
    }
    // Delay a return to the origin until a subsequent vertex proves it
    // is internal. ClosePath itself does not move the delta cursor.
    let mut pending = false;
    for p in iter {
        if ring && p == first {
            pending = cursor != first;
            continue;
        }
        if pending {
            delta(out, cursor, first)?;
            cursor = first;
            count += 1;
            pending = false;
        }
        if !is_points && p == cursor {
            continue;
        }
        delta(out, cursor, p)?;
        cursor = p;
        count += 1;
        if count > u32::MAX >> 3 {
            return Err(Error::Geometry);
        }
    }
    if ring {
        if count < 2 {
            return Err(Error::Geometry);
        }
        out.word(GEOM_COMMAND_CLOSE_PATH_WITH_COUNT1);
    } else if count == 0 {
        out.word(0);
        out.word(0);
        count = 1;
    }
    let op = if is_points {
        GEOM_COMMAND_MOVE_TO
    } else {
        GEOM_COMMAND_LINE_TO
    };
    out.set_command(pos, (count << 3) | op);
    Ok(cursor)
}

#[inline]
fn delta(out: &mut impl Commands, prev: [i32; 2], p: [i32; 2]) -> Result<(), Error> {
    for axis in 0..2 {
        let value = p[axis]
            .checked_sub(prev[axis])
            .ok_or(Error::CoordinateOverflow)?;
        out.word(zigzag(value));
    }
    Ok(())
}

/// Decoded geometry types from MVT.
#[derive(Debug, Clone, PartialEq)]
pub enum DecodedGeometry {
    /// Point geometries (multiple points).
    Points(Vec<[i32; 2]>),
    /// LineString geometries (multiple linestrings).
    LineStrings(Vec<Vec<[i32; 2]>>),
    /// Polygon geometries (multiple polygons, each with rings).
    Polygons(Vec<Vec<Vec<[i32; 2]>>>),
}

/// Alias for DecodedGeometry for convenience.
pub type Geometry = DecodedGeometry;

/// Decode an entire feature from unpacked MVT command words.
/// Each call starts at the origin and validates the same commands as
/// [`GeometryRef`](crate::codec::GeometryRef). Empty input is invalid.
pub struct GeometryDecoder<'a> {
    buf: &'a [u32],
}

impl<'a> GeometryDecoder<'a> {
    /// Borrow one feature's geometry field.
    pub fn new(buf: &'a [u32]) -> Self {
        Self { buf }
    }

    /// Decode points in wire order.
    pub fn decode_points(&self) -> Result<Vec<[i32; 2]>, Error> {
        GeometryType::decode_point_words(self.buf)
    }

    /// Decode all line strings in wire order.
    pub fn decode_line_strings(&self) -> Result<Vec<Vec<[i32; 2]>>, Error> {
        GeometryType::LineString.decode_path_words(self.buf)
    }

    /// Group rings by winding, omitting the implicit closing vertex.
    /// This does not validate polygon topology.
    pub fn decode_polygons(&self) -> Result<Vec<Vec<Vec<[i32; 2]>>>, Error> {
        let mut polygons = Vec::new();
        let mut current = Vec::new();
        for mut ring in GeometryType::Polygon.decode_path_words(self.buf)? {
            ring.pop();
            if !current.is_empty() && calculate_signed_area(&ring) > 0.0 {
                polygons.push(core::mem::take(&mut current));
            }
            current.push(ring);
        }
        if !current.is_empty() {
            polygons.push(current);
        }
        Ok(polygons)
    }
}

/// Calculates the signed area of a ring using the shoelace formula
/// Positive area means clockwise (exterior ring), negative means counter-clockwise (interior ring)
fn calculate_signed_area(ring: &[[i32; 2]]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }

    let mut area = 0i128;
    for i in 0..ring.len() {
        let j = (i + 1) % ring.len();
        area += ring[i][0] as i128 * ring[j][1] as i128;
        area -= ring[j][0] as i128 * ring[i][1] as i128;
    }
    area as f64 / 2.0
}

/// zig-zag encoding
///
/// See: https://protobuf.dev/programming-guides/encoding/#signed-ints
#[inline]
fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

/// zig-zag decoding
#[inline]
pub(crate) fn unzigzag(v: u32) -> i32 {
    ((v >> 1) as i32) ^ (-((v & 1) as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zigzag() {
        assert_eq!(zigzag(0), 0);
        assert_eq!(zigzag(-1), 1);
        assert_eq!(zigzag(1), 2);
        assert_eq!(zigzag(-2), 3);
        assert_eq!(zigzag(2), 4);
        assert_eq!(zigzag(4096), 8192);
        assert_eq!(zigzag(-4096), 8191);
    }

    #[test]
    fn test_linestring_with_two_vertices() {
        // Test that linestrings with exactly 2 vertices work correctly
        let mut encoder = GeometryEncoder::new();
        encoder.add_line_string([[0, 0], [10, 10]]).unwrap();
        let geometry = encoder.into_vec();

        // Expected: MoveTo(1) + coords(2) + LineTo(1) + coords(2)
        assert_eq!(geometry.len(), 6);
        assert_eq!(geometry[0], GEOM_COMMAND_MOVE_TO_WITH_COUNT1); // MoveTo with count=1
        assert_eq!(geometry[1], zigzag(0)); // dx = 0
        assert_eq!(geometry[2], zigzag(0)); // dy = 0
        assert_eq!(geometry[3], GEOM_COMMAND_LINE_TO | (1 << 3)); // LineTo with count=1
        assert_eq!(geometry[4], zigzag(10)); // dx = 10
        assert_eq!(geometry[5], zigzag(10)); // dy = 10
    }

    #[test]
    fn test_linestring_with_duplicate_points_filtered() {
        // Test that duplicate consecutive points are filtered out
        // This simulates what happens at low zoom levels
        let mut encoder = GeometryEncoder::new();
        encoder.add_line_string([[0, 0], [0, 0], [0, 0]]).unwrap();
        let geometry = encoder.into_vec();

        // Expected: MoveTo(1) + coords(2) + LineTo(1) + coords(2) [zero-length segment]
        assert_eq!(geometry.len(), 6);
        assert_eq!(geometry[0], GEOM_COMMAND_MOVE_TO_WITH_COUNT1);
        assert_eq!(geometry[3], GEOM_COMMAND_LINE_TO | (1 << 3)); // LineTo with count=1
        assert_eq!(geometry[4], 0); // dx = 0 (repeated point)
        assert_eq!(geometry[5], 0); // dy = 0 (repeated point)
    }

    #[test]
    fn test_unzigzag() {
        assert_eq!(unzigzag(0), 0);
        assert_eq!(unzigzag(1), -1);
        assert_eq!(unzigzag(2), 1);
        assert_eq!(unzigzag(3), -2);
        assert_eq!(unzigzag(4), 2);
        assert_eq!(unzigzag(8192), 4096);
        assert_eq!(unzigzag(8191), -4096);
    }

    #[test]
    fn test_zigzag_roundtrip() {
        for v in [-4096, -100, -1, 0, 1, 100, 4096] {
            assert_eq!(unzigzag(zigzag(v)), v);
        }
    }

    #[test]
    fn test_decode_points() {
        // Encode points
        let mut encoder = GeometryEncoder::new();
        let points = [[10, 20], [10, 20], [30, 40], [50, 60]];
        encoder.add_points(points).unwrap();
        let geometry = encoder.into_vec();

        // Decode points
        let decoder = GeometryDecoder::new(&geometry);
        let decoded = decoder.decode_points().unwrap();

        assert_eq!(decoded, points);
    }

    #[test]
    fn test_decode_single_linestring() {
        // Encode a linestring
        let mut encoder = GeometryEncoder::new();
        let linestring = [[0, 0], [10, 10], [20, 20]];
        encoder.add_line_string(linestring).unwrap();
        let geometry = encoder.into_vec();

        // Decode linestring
        let decoder = GeometryDecoder::new(&geometry);
        let decoded = decoder.decode_line_strings().unwrap();

        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0], linestring);
    }

    #[test]
    fn test_decode_multiple_linestrings() {
        // Encode multiple linestrings
        let mut encoder = GeometryEncoder::new();
        let ls1 = [[0, 0], [10, 10]];
        let ls2 = [[100, 100], [110, 110], [120, 120]];
        encoder.add_line_string(ls1).unwrap();
        encoder.add_line_string(ls2).unwrap();
        let geometry = encoder.into_vec();

        // Decode linestrings
        let decoder = GeometryDecoder::new(&geometry);
        let decoded = decoder.decode_line_strings().unwrap();

        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0], ls1);
        assert_eq!(decoded[1], ls2);
    }

    #[test]
    fn test_decode_polygon_single_ring() {
        // Encode a simple polygon (exterior ring only)
        let mut encoder = GeometryEncoder::new();
        let ring = [[0, 0], [100, 0], [100, 100], [0, 100]];
        encoder.add_ring(ring).unwrap();
        let geometry = encoder.into_vec();

        // Decode polygon
        let decoder = GeometryDecoder::new(&geometry);
        let decoded = decoder.decode_polygons().unwrap();

        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].len(), 1);
        assert_eq!(decoded[0][0], ring);
    }

    #[test]
    fn test_decode_polygon_with_holes() {
        // Encode a polygon with holes
        let mut encoder = GeometryEncoder::new();
        // Holes must be counter-clockwise (reverse order)
        let exterior = [[0, 0], [100, 0], [100, 100], [0, 100]]; // clockwise
        let hole1 = [[10, 10], [10, 20], [20, 20], [20, 10]]; // counter-clockwise
        let hole2 = [[30, 30], [30, 40], [40, 40], [40, 30]]; // counter-clockwise
        encoder.add_ring(exterior).unwrap();
        encoder.add_ring(hole1).unwrap();
        encoder.add_ring(hole2).unwrap();
        let geometry = encoder.into_vec();

        // Decode polygon
        let decoder = GeometryDecoder::new(&geometry);
        let decoded = decoder.decode_polygons().unwrap();

        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].len(), 3);
        assert_eq!(decoded[0][0], exterior);
        assert_eq!(decoded[0][1], hole1);
        assert_eq!(decoded[0][2], hole2);
    }

    #[test]
    fn test_decode_multiple_polygons() {
        // Encode multiple polygons
        let mut encoder = GeometryEncoder::new();

        // First polygon with hole
        let poly1_ring1 = [[0, 0], [50, 0], [50, 50], [0, 50]]; // clockwise exterior
        let poly1_ring2 = [[10, 10], [10, 20], [20, 20], [20, 10]]; // counter-clockwise hole
        encoder.add_ring(poly1_ring1).unwrap();
        encoder.add_ring(poly1_ring2).unwrap();

        // Second polygon (simple)
        let poly2_ring1 = [[100, 100], [150, 100], [150, 150], [100, 150]]; // clockwise exterior
        encoder.add_ring(poly2_ring1).unwrap();

        let geometry = encoder.into_vec();

        // Decode polygons
        let decoder = GeometryDecoder::new(&geometry);
        let decoded = decoder.decode_polygons().unwrap();

        // With proper signed area detection, we should get 2 separate polygons
        // poly1_ring1 is clockwise (exterior), poly1_ring2 is counter-clockwise (hole), poly2_ring1 is clockwise (exterior)
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].len(), 2); // First polygon with 1 exterior + 1 hole
        assert_eq!(decoded[0][0], poly1_ring1);
        assert_eq!(decoded[0][1], poly1_ring2);
        assert_eq!(decoded[1].len(), 1); // Second polygon with just 1 exterior
        assert_eq!(decoded[1][0], poly2_ring1);
    }
}
