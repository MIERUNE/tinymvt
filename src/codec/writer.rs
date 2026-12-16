use super::{Error, GeometryType};
use crate::geometry::{Commands, encode_path};
use crate::vector_tile::{Tile, tile::Value};
use core::borrow::Borrow;

fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

#[inline]
fn word(out: &mut Vec<u8>, mut n: u32) {
    // Tile deltas and tag indices usually fit in one or two bytes.
    if n < 128 {
        out.push(n as u8);
        return;
    }
    if n < 16384 {
        out.extend_from_slice(&[n as u8 | 128, (n >> 7) as u8]);
        return;
    }
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

// Reserve the common length prefix. Only shift bytes when its width differs.
#[inline]
fn finish<const WIDTH: usize>(out: &mut Vec<u8>, start: usize) {
    let end = out.len();
    let mut n = end - start - WIDTH;
    if WIDTH == 1 && n < 128 {
        out[start] = n as u8;
        return;
    }
    let len = (usize::BITS - n.leading_zeros()).div_ceil(7).max(1) as usize;
    if len != WIDTH {
        if len > WIDTH {
            out.resize(end + len - WIDTH, 0)
        }
        out.copy_within(start + WIDTH..end, start + len);
        out.truncate(start + len + n);
    }
    for byte in &mut out[start..start + len - 1] {
        *byte = n as u8 | 128;
        n >>= 7;
    }
    out[start + len - 1] = n as u8;
}

#[inline]
fn packed(out: &mut Vec<u8>, key: u8, items: &[u32]) {
    if items.is_empty() {
        return;
    }
    out.extend_from_slice(&[key, 0]);
    let start = out.len() - 1;
    for &v in items {
        word(out, v);
    }
    finish::<1>(out, start)
}

#[inline]
fn text(out: &mut Vec<u8>, key: u8, s: &str) {
    out.push(key);
    varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

// Fields in number order. Every present field is written, as in proto2.
fn value(out: &mut Vec<u8>, v: &Value) {
    if let Some(s) = &v.string_value {
        text(out, 10, s)
    }
    if let Some(x) = v.float_value {
        out.push(21);
        out.extend_from_slice(&x.to_le_bytes())
    }
    if let Some(x) = v.double_value {
        out.push(25);
        out.extend_from_slice(&x.to_le_bytes())
    }
    if let Some(x) = v.int_value {
        out.push(32);
        varint(out, x as u64)
    }
    if let Some(x) = v.uint_value {
        out.push(40);
        varint(out, x)
    }
    if let Some(x) = v.sint_value {
        out.push(48);
        varint(out, ((x << 1) ^ (x >> 63)) as u64)
    }
    if let Some(x) = v.bool_value {
        out.extend_from_slice(&[56, x as u8])
    }
}

/// Replace the buffer contents with the uncompressed tile, reusing its allocation.
/// The caller supplies valid MVT tags and geometry commands.
pub fn encode_into(tile: &Tile, out: &mut Vec<u8>) {
    let mut writer = TileWriter::new(out);
    for layer in &tile.layers {
        writer.layer(&layer.name, layer.version, layer.extent, |w| {
            for f in &layer.features {
                w.feature(f.id, f.r#type, &f.tags, &f.geometry);
            }
            for key in &layer.keys {
                w.key(key);
            }
            for v in &layer.values {
                w.value(v);
            }
        });
    }
}

/// Write an uncompressed tile directly from borrowed feature data.
/// Each layer is complete when its callback returns.
///
/// ```
/// use tinymvt::codec::{TileWriter,TileRef};
/// let mut bytes=Vec::new();
/// TileWriter::new(&mut bytes).layer("places",2,Some(4096),|layer|{
///     layer.feature(Some(1),Some(1),&[],&[9,2,4]);
/// });
/// assert_eq!(TileRef::parse(&bytes).unwrap().layers[0].features.len(),1);
/// ```
pub struct TileWriter<'a> {
    out: &'a mut Vec<u8>,
}
impl<'a> TileWriter<'a> {
    /// Clear the destination while retaining its allocation.
    pub fn new(out: &'a mut Vec<u8>) -> Self {
        out.clear();
        Self { out }
    }
    /// Append a layer in the order supplied by the caller.
    pub fn layer(
        &mut self,
        name: &str,
        version: u32,
        extent: Option<u32>,
        write: impl FnOnce(&mut LayerWriter<'_>),
    ) {
        let out = &mut *self.out;
        out.push(26);
        let start = out.len();
        out.extend_from_slice(&[0, 0]);
        text(out, 10, name);
        write(&mut LayerWriter { out });
        if let Some(extent) = extent {
            out.push(40);
            word(out, extent)
        }
        out.push(120);
        word(out, version);
        finish::<2>(out, start);
    }
}

/// A layer being written by [`TileWriter::layer`]. Dictionary entries may follow features.
pub struct LayerWriter<'a> {
    out: &'a mut Vec<u8>,
}
impl LayerWriter<'_> {
    /// Write a feature with a raw protobuf geometry type. The caller supplies
    /// valid alternating key/value indices and encoded MVT geometry commands.
    /// Both slices may be reused immediately after this call.
    pub fn feature(&mut self, id: Option<u64>, kind: Option<i32>, tags: &[u32], geometry: &[u32]) {
        let start = self.header(id, kind, tags);
        packed(self.out, 34, geometry);
        finish::<1>(self.out, start)
    }

    /// Write coordinates directly as packed varints. Each item is a path
    /// (a group of points, a line, or a polygon ring). Supply valid dictionary
    /// indices and ring winding. On error the feature is omitted entirely.
    ///
    /// ```
    /// use tinymvt::codec::{GeometryType, TileWriter};
    /// let line = [[0, 0], [10, 20]];
    /// let mut bytes = Vec::new();
    /// TileWriter::new(&mut bytes).layer("roads", 2, Some(4096), |layer| {
    ///     layer.feature_paths(Some(1), GeometryType::LineString, &[], [&line[..]]).unwrap();
    /// });
    /// ```
    pub fn feature_paths<I, P>(
        &mut self,
        id: Option<u64>,
        kind: GeometryType,
        tags: &[u32],
        paths: I,
    ) -> Result<(), Error>
    where
        I: IntoIterator<Item = P>,
        P: IntoIterator,
        P::Item: Borrow<[i32; 2]>,
    {
        if !tags.len().is_multiple_of(2) {
            return Err(Error::Tag);
        }
        if kind == GeometryType::Unknown {
            return Err(Error::Geometry);
        }
        let checkpoint = self.out.len();
        let start = self.header(id, Some(kind as i32), tags);
        self.out.extend_from_slice(&[34, 0]);
        let prefix = self.out.len() - 1;
        let mut cursor = [0; 2];
        for path in paths {
            match encode_path(
                self.out,
                cursor,
                kind,
                path.into_iter().map(|p| *p.borrow()),
            ) {
                Ok(next) => cursor = next,
                Err(e) => {
                    self.out.truncate(checkpoint);
                    return Err(e);
                }
            }
        }
        if self.out.len() == prefix + 1 {
            self.out.truncate(checkpoint);
            return Err(Error::Geometry);
        }
        finish::<1>(self.out, prefix);
        finish::<1>(self.out, start);
        Ok(())
    }

    fn header(&mut self, id: Option<u64>, kind: Option<i32>, tags: &[u32]) -> usize {
        let out = &mut *self.out;
        out.extend_from_slice(&[18, 0]);
        let start = out.len() - 1;
        if let Some(id) = id {
            out.push(8);
            varint(out, id);
        }
        packed(out, 18, tags);
        if let Some(ty) = kind {
            if (ty as u32) < 128 {
                out.extend_from_slice(&[24, ty as u8]);
            } else {
                out.push(24);
                varint(out, ty as u64);
            }
        }
        start
    }
    /// Append a key in dictionary index order.
    pub fn key(&mut self, key: &str) {
        text(self.out, 26, key)
    }
    /// Append a value in dictionary index order.
    pub fn value(&mut self, v: &Value) {
        self.out.extend_from_slice(&[34, 0]);
        let start = self.out.len() - 1;
        value(self.out, v);
        finish::<1>(self.out, start);
    }
}

impl Commands for Vec<u8> {
    fn position(&self) -> usize {
        self.len()
    }
    fn word(&mut self, n: u32) {
        word(self, n)
    }
    fn set_command(&mut self, pos: usize, n: u32) {
        if n < 128 {
            self[pos] = n as u8;
            return;
        }
        let len = self.len();
        let width = (u32::BITS - n.leading_zeros()).div_ceil(7) as usize;
        self.resize(len + width - 1, 0);
        self.copy_within(pos + 1..len, pos + width);
        let mut n = n;
        for byte in &mut self[pos..pos + width - 1] {
            *byte = n as u8 | 128;
            n >>= 7;
        }
        self[pos + width - 1] = n as u8;
    }
}
