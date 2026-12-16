use super::{Error, GeometryType};

fn kind(n: u32) -> Result<GeometryType> {
    GeometryType::try_from(n as i32)
}

use std::borrow::Cow;

type Result<T> = std::result::Result<T, Error>;

struct Input<'a>(&'a [u8]);
impl<'a> Input<'a> {
    #[inline]
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Error::Truncated)?;
        self.0 = tail;
        Ok(head)
    }
    #[inline]
    fn int(&mut self) -> Result<u64> {
        let (&first, rest) = self.0.split_first().ok_or(Error::Truncated)?;
        self.0 = rest;
        if first < 128 {
            return Ok(first as u64);
        }
        let (&second, rest) = rest.split_first().ok_or(Error::Truncated)?;
        self.0 = rest;
        let low = u64::from(first & 127) | (u64::from(second & 127) << 7);
        if second < 128 {
            Ok(low)
        } else {
            self.long(low)
        }
    }
    fn long(&mut self, mut value: u64) -> Result<u64> {
        for shift in (14..64).step_by(7) {
            let byte = self.take(1)?[0];
            if shift == 63 && byte > 1 {
                return Err(Error::Varint);
            }
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(Error::Varint)
    }
    #[inline]
    fn word(&mut self) -> Result<u32> {
        self.int()?.try_into().map_err(|_| Error::Varint)
    }
    #[inline(always)]
    fn point(&mut self, cursor: &mut [i32; 2]) -> Result<[i32; 2]> {
        let x = self.delta()?;
        let y = self.delta()?;
        Self::advance(cursor, x, y)
    }

    #[inline(always)]
    fn advance(cursor: &mut [i32; 2], x: i32, y: i32) -> Result<[i32; 2]> {
        cursor[0] = cursor[0].checked_add(x).ok_or(Error::CoordinateOverflow)?;
        cursor[1] = cursor[1].checked_add(y).ok_or(Error::CoordinateOverflow)?;
        Ok(*cursor)
    }
    #[inline(always)]
    fn delta(&mut self) -> Result<i32> {
        let n = match self.0 {
            [a, tail @ ..] if *a < 128 => {
                self.0 = tail;
                u32::from(*a)
            }
            [a, b, tail @ ..] if *b < 128 => {
                self.0 = tail;
                u32::from(a & 127) | u32::from(*b) << 7
            }
            _ => self.word()?,
        };
        Ok((n >> 1) as i32 ^ -((n & 1) as i32))
    }
    #[inline]
    fn bytes(&mut self) -> Result<&'a [u8]> {
        let n = self.word()? as usize;
        self.take(n)
    }
    fn text(&mut self) -> Result<&'a str> {
        std::str::from_utf8(self.bytes()?).map_err(|_| Error::Utf8)
    }
    #[inline]
    fn consume(&mut self, tag: u8) -> bool {
        if let Some((&first, tail)) = self.0.split_first()
            && first == tag
        {
            self.0 = tail;
            return true;
        }
        false
    }
    fn skip(&mut self, key: u32) -> Result<()> {
        if key < 8 {
            return Err(Error::Field);
        }
        match key & 7 {
            0 => {
                self.int()?;
            }
            1 => {
                self.take(8)?;
            }
            2 => {
                self.bytes()?;
            }
            5 => {
                self.take(4)?;
            }
            _ => return Err(Error::Field),
        }
        Ok(())
    }
    // A repeated field may be split across packed and unpacked occurrences.
    fn append(&mut self, dst: &mut Cow<'a, [u8]>, packed: bool) -> Result<()> {
        let bytes = if packed {
            self.bytes()?
        } else {
            let before = self.0;
            self.word()?;
            &before[..before.len() - self.0.len()]
        };
        // Each packed payload must end on a varint boundary. Otherwise
        // concatenating fields can silently complete a truncated integer.
        if dst.last().is_some_and(|byte| byte & 0x80 != 0) {
            return Err(Error::Truncated);
        }
        if dst.is_empty() {
            *dst = Cow::Borrowed(bytes)
        } else {
            dst.to_mut().extend_from_slice(bytes)
        }
        Ok(())
    }
}

/// A scalar in the layer dictionary. Strings borrow the input tile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueRef<'a> {
    String(&'a str),
    Float(f32),
    Double(f64),
    Int(i64),
    Uint(u64),
    Sint(i64),
    Bool(bool),
    Null,
}
impl<'a> ValueRef<'a> {
    pub(super) fn from_bytes(bytes: &'a [u8]) -> Result<Self> {
        Self::read(Input(bytes))
    }

    fn read(mut input: Input<'a>) -> Result<Self> {
        let mut v = Self::Null;
        while !input.0.is_empty() {
            v = match input.word()? {
                10 => Self::String(input.text()?),
                21 => Self::Float(f32::from_le_bytes(input.take(4)?.try_into().unwrap())),
                25 => Self::Double(f64::from_le_bytes(input.take(8)?.try_into().unwrap())),
                32 => Self::Int(input.int()? as i64),
                40 => Self::Uint(input.int()?),
                48 => {
                    let n = input.int()?;
                    Self::Sint((n >> 1) as i64 ^ -((n & 1) as i64))
                }
                56 => Self::Bool(input.int()? != 0),
                k if k >> 3 <= 7 => return Err(Error::Field),
                k => {
                    input.skip(k)?;
                    continue;
                }
            }
        }
        Ok(v)
    }
}

/// A layer dictionary and its features in wire order.
#[derive(Debug)]
pub struct LayerRef<'a, F = FeatureRef<'a>> {
    pub name: &'a str,
    pub version: u32,
    pub extent: u32,
    pub keys: Vec<&'a str>,
    pub values: Vec<ValueRef<'a>>,
    pub features: Vec<F>,
}

/// Borrowed view of a tile, without gzip decompression.
#[derive(Debug)]
pub struct TileRef<'a> {
    pub layers: Vec<LayerRef<'a>>,
}
impl<'a> TileRef<'a> {
    /// Read the envelope and dictionaries. Packed fields are checked when consumed.
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        Self::select(data, |_| true)
    }
    /// Visit only layer headers. Scanning stops at the first name inside each
    /// layer. Call LayerEntry::decode to check the remainder of the layer.
    pub fn index(data: &'a [u8]) -> Result<Vec<LayerEntry<'a>>> {
        let mut entries = Vec::new();
        Self::visit_layers(data, |entry| {
            entries.push(entry);
            Ok(())
        })?;
        Ok(entries)
    }
    /// Skip unselected layers before reading their features and dictionaries.
    pub fn select(data: &'a [u8], mut keep: impl FnMut(&str) -> bool) -> Result<Self> {
        let mut layers = Vec::new();
        Self::visit_layers(data, |entry| {
            if keep(entry.name) {
                layers.push(entry.decode()?)
            }
            Ok(())
        })?;
        Ok(Self { layers })
    }
    /// Visit layer headers in wire order without allocating an index.
    /// Returning an error from the callback stops the scan.
    ///
    /// Keep packed geometry in the input until a filter accepts a feature.
    /// Evaluate geometry-dependent filters only after expanding coordinates.
    ///
    /// ```
    /// # fn roads(bytes: &[u8]) -> Result<(), tinymvt::codec::Error> {
    /// use tinymvt::codec::{TileRef, ValueRef};
    /// let mut tags = Vec::new();
    /// TileRef::visit_layers(bytes, |entry| {
    ///     if entry.name != "transportation" { return Ok(()); }
    ///     let layer = entry.decode_into(&mut tags, |f, range| Ok((f, range)))?;
    ///     for (feature, range) in layer.features {
    ///         if tags[range].chunks_exact(2).any(|pair| {
    ///             layer.keys[pair[0] as usize] == "class"
    ///                 && layer.values[pair[1] as usize] == ValueRef::String("primary")
    ///         }) {
    ///             let paths = feature.decode_paths()?;
    ///             println!("{} paths", paths.len());
    ///         }
    ///     }
    ///     Ok(())
    /// })
    /// # }
    /// ```
    pub fn visit_layers(
        data: &'a [u8],
        mut layer: impl FnMut(LayerEntry<'a>) -> Result<()>,
    ) -> Result<()> {
        let mut tile = Input(data);

        while !tile.0.is_empty() {
            let k = tile.word()?;
            if k != 26 {
                if k >> 3 == 3 {
                    return Err(Error::Field);
                }
                tile.skip(k)?;
                continue;
            }
            let bytes = tile.bytes()?;
            let mut scan = Input(bytes);
            let name = loop {
                if scan.0.is_empty() {
                    return Err(Error::Layer);
                }
                let k = scan.word()?;
                if k == 10 {
                    break scan.text()?;
                }
                scan.skip(k)?;
            };
            if name.is_empty() {
                return Err(Error::Layer);
            }
            layer(LayerEntry { name, bytes })?;
        }
        Ok(())
    }
}

/// Name and original message bytes for an independently decodable layer.
#[derive(Debug, Clone, Copy)]
pub struct LayerEntry<'a> {
    pub name: &'a str,
    bytes: &'a [u8],
}
impl<'a> LayerEntry<'a> {
    pub fn decode(self) -> Result<LayerRef<'a>> {
        self.decode_with(Ok)
    }

    /// Replace `tags` with alternating key/value dictionary indices. Build one
    /// caller-defined row per feature, in wire order, without a temporary row
    /// array. Geometry stays packed until the callback requests it.
    ///
    /// Ranges index individual u32s. Dictionaries can follow features in MVT,
    /// so bounds are checked after the callbacks. On error the buffer is empty
    /// and callback side effects are not rolled back.
    ///
    /// ```
    /// # fn read(data: &[u8]) -> Result<(), tinymvt::codec::Error> {
    /// use tinymvt::codec::TileRef;
    /// let mut tags = Vec::new();
    /// for entry in TileRef::index(data)? {
    ///     if entry.name != "transportation" { continue; }
    ///     let layer = entry.decode_into(&mut tags, |f, range| Ok((f.id, f.kind, range)))?;
    ///     for (id, kind, range) in layer.features {
    ///         for pair in tags[range].chunks_exact(2) {
    ///             let key = layer.keys[pair[0] as usize];
    ///             let value = layer.values[pair[1] as usize];
    ///             println!("{id:?} {kind:?} {key}={value:?}");
    ///         }
    ///     }
    /// }
    /// # Ok(()) }
    /// ```
    pub fn decode_into<F>(
        self,
        tags: &mut Vec<u32>,
        mut map: impl FnMut(FeatureRef<'a>, std::ops::Range<usize>) -> Result<F>,
    ) -> Result<LayerRef<'a, F>> {
        tags.clear();
        let result = self
            .decode_with(|f| {
                let start = tags.len();
                unpack_tags(&f.tags, tags)?;
                map(f, start..tags.len())
            })
            .and_then(|layer| {
                for &[k, v] in tags.as_chunks::<2>().0 {
                    if k as usize >= layer.keys.len() || v as usize >= layer.values.len() {
                        return Err(Error::Tag);
                    }
                }
                Ok(layer)
            });
        if result.is_err() {
            tags.clear();
        }
        result
    }

    #[inline(always)]
    fn decode_with<F>(
        self,
        map: impl FnMut(FeatureRef<'a>) -> Result<F>,
    ) -> Result<LayerRef<'a, F>> {
        self.read_layer(map, |values, bytes| {
            values.push(ValueRef::from_bytes(bytes)?);
            Ok(())
        })
    }

    pub(super) fn read_layer<F>(
        self,
        mut map: impl FnMut(FeatureRef<'a>) -> Result<F>,
        mut read_value: impl FnMut(&mut Vec<ValueRef<'a>>, &'a [u8]) -> Result<()>,
    ) -> Result<LayerRef<'a, F>> {
        let Self { name, bytes } = self;
        let mut layer = LayerRef {
            name,
            version: 1,
            extent: 4096,
            keys: Vec::new(),
            values: Vec::new(),
            // Bound speculative allocation for layers dominated by a single feature.
            features: Vec::with_capacity((bytes.len() / 48).min(512)),
        };
        let mut src = Input(bytes);
        while !src.0.is_empty() {
            match src.word()? {
                10 => {
                    if src.text()? != name {
                        return Err(Error::Layer);
                    }
                }
                18 => layer
                    .features
                    .push(map(FeatureRef::read(Input(src.bytes()?))?)?),
                26 => layer.keys.push(src.text()?),
                34 => read_value(&mut layer.values, src.bytes()?)?,
                40 => layer.extent = src.word()?,
                120 => layer.version = src.word()?,
                k if matches!(k >> 3, 1..=5 | 15) => return Err(Error::Field),
                k => src.skip(k)?,
            }
        }
        if !matches!(layer.version, 1 | 2) || layer.extent == 0 {
            return Err(Error::Layer);
        }
        Ok(layer)
    }
}

/// Feature metadata. Contiguous packed tags and commands stay in the input slice.
#[derive(Debug)]
pub struct FeatureRef<'a> {
    pub id: Option<u64>,
    pub kind: GeometryType,
    tags: Cow<'a, [u8]>,
    geometry: Cow<'a, [u8]>,
}
impl<'a> FeatureRef<'a> {
    #[inline]
    fn read(mut src: Input<'a>) -> Result<Self> {
        let mut f = Self {
            id: None,
            kind: GeometryType::Unknown,
            tags: Cow::Borrowed(&[]),
            geometry: Cow::Borrowed(&[]),
        };
        // Common field order. The loop below handles repeated and reordered fields.
        if src.consume(8) {
            f.id = Some(src.int()?)
        }
        if src.consume(18) {
            f.tags = Cow::Borrowed(src.bytes()?);
        }
        if src.consume(24) {
            f.kind = kind(src.word()?)?;
        }
        if src.consume(34) {
            f.geometry = Cow::Borrowed(src.bytes()?);
        }
        while !src.0.is_empty() {
            match src.word()? {
                8 => f.id = Some(src.int()?),
                k @ (16 | 18) => src.append(&mut f.tags, k == 18)?,
                24 => f.kind = kind(src.word()?)?,
                k @ (32 | 34) => src.append(&mut f.geometry, k == 34)?,
                k if k >> 3 <= 4 => return Err(Error::Field),
                k => src.skip(k)?,
            }
        }
        Ok(f)
    }
    /// Visit tag pairs, checking indices against the supplied layer.
    /// Pairs preceding an invalid pair may already have been visited.
    pub fn visit_tags(&self, layer: &LayerRef<'_>, mut pair: impl FnMut(u32, u32)) -> Result<()> {
        self.visit_indices(|k, v| {
            if k as usize >= layer.keys.len() || v as usize >= layer.values.len() {
                return Err(Error::Tag);
            }
            pair(k, v);
            Ok(())
        })
    }

    pub(super) fn visit_indices(&self, mut pair: impl FnMut(u32, u32) -> Result<()>) -> Result<()> {
        let mut input = Input(&self.tags);
        while !input.0.is_empty() {
            let k = input.word()?;
            if input.0.is_empty() {
                return Err(Error::Tag);
            }
            let v = input.word()?;
            pair(k, v)?;
        }
        Ok(())
    }

    /// Retain only the geometry and type, dropping any owned tag data.
    pub fn into_geometry(self) -> GeometryRef<'a> {
        GeometryRef {
            kind: self.kind,
            bytes: self.geometry,
        }
    }

    /// Borrow the geometry without copying even fragmented command data.
    pub fn geometry(&self) -> GeometryRef<'_> {
        GeometryRef {
            kind: self.kind,
            bytes: Cow::Borrowed(&self.geometry),
        }
    }

    /// See [`GeometryRef::decode_commands_into`].
    pub fn decode_commands_into(&self, out: &mut Vec<u32>) -> Result<()> {
        self.geometry().decode_commands_into(out)
    }

    /// See [`GeometryRef::append_paths_with_offsets`].
    pub fn append_paths_with_offsets(
        &self,
        points: &mut Vec<[i32; 2]>,
        offsets: &mut Vec<u32>,
    ) -> Result<()> {
        self.geometry().append_paths_with_offsets(points, offsets)
    }

    /// See [`GeometryRef::append_paths`].
    pub fn append_paths(&self, points: &mut Vec<[i32; 2]>, ends: &mut Vec<usize>) -> Result<()> {
        self.geometry().append_paths(points, ends)
    }

    /// Packed geometry commands, including any fragments joined during parsing.
    /// Copy these bytes and retain the kind to defer decoding beyond the tile's lifetime.
    pub fn packed_commands(&self) -> &[u8] {
        &self.geometry
    }

    /// See [`GeometryRef::decode_paths`].
    pub fn decode_paths(&self) -> Result<Vec<Vec<[i32; 2]>>> {
        self.geometry().decode_paths()
    }
}

/// Packed MVT commands independent of the feature's ID and tags.
/// Contiguous commands borrow the tile. Split fields use an owned buffer.
#[derive(Debug)]
pub struct GeometryRef<'a> {
    kind: GeometryType,
    bytes: Cow<'a, [u8]>,
}
impl<'a> GeometryRef<'a> {
    /// Borrow packed commands, as returned by [`FeatureRef::packed_commands`].
    /// The decoder checks commands when reading coordinates.
    pub fn from_packed(kind: GeometryType, commands: &'a [u8]) -> Self {
        Self {
            kind,
            bytes: Cow::Borrowed(commands),
        }
    }

    /// Borrow the packed varints without expanding the geometry.
    pub fn packed_commands(&self) -> &[u8] {
        &self.bytes
    }

    /// Geometry type used to interpret the command stream.
    pub fn kind(&self) -> GeometryType {
        self.kind
    }

    /// Replace the buffer with raw geometry command words. This checks the
    /// varints only. Use `append_paths` for validated coordinates.
    pub fn decode_commands_into(&self, out: &mut Vec<u32>) -> Result<()> {
        out.clear();
        unpack(&self.bytes, out)
    }

    /// Append tile coordinates and exclusive path ends to reusable buffers.
    /// Points each occupy one path. Polygon rings include their closing point.
    /// On failure both buffers retain their original contents.
    pub fn append_paths(&self, points: &mut Vec<[i32; 2]>, ends: &mut Vec<usize>) -> Result<()> {
        let before = (points.len(), ends.len());
        let result = self
            .kind
            .paths(&self.bytes, &mut (&mut *points, &mut *ends));
        if result.is_err() {
            points.truncate(before.0);
            ends.truncate(before.1)
        }
        result
    }

    /// Append paths using absolute vertex offsets, including the initial zero.
    /// Start with two empty vectors or reuse the buffers from previous calls.
    /// A feature starting at path `s` and ending before `e` uses `offsets[s..=e]`.
    /// Only the first and last existing offsets are checked. Both buffers are
    /// restored on decode failure or if the coordinate count exceeds `u32::MAX`.
    pub fn append_paths_with_offsets(
        &self,
        points: &mut Vec<[i32; 2]>,
        offsets: &mut Vec<u32>,
    ) -> Result<()> {
        if offsets.first().is_some_and(|&first| first != 0)
            || (offsets.is_empty() && !points.is_empty())
        {
            return Err(Error::Geometry);
        }
        self.append_paths_with_transform(points, offsets, std::convert::identity)
    }

    /// Return the coordinates of a single point without allocating.
    ///
    /// Returns `None` for other geometry types, multipoints and malformed
    /// commands. Use [`Self::decode_compact`] to distinguish errors.
    #[inline]
    pub fn single_point(&self) -> Option<[i32; 2]> {
        if self.kind != GeometryType::Point {
            return None;
        }
        let mut input = Input(&self.bytes);
        // Exactly one MoveTo with count 1, followed by its two deltas.
        if input.word().ok()? != 9 {
            return None;
        }
        let point = input.point(&mut [0, 0]).ok()?;
        input.0.is_empty().then_some(point)
    }

    /// Append transformed coordinates with absolute path offsets, including
    /// the initial boundary. Empty offsets start at the current point count
    /// (zero for a fresh buffer). An existing last offset must match that count.
    /// A nonzero first offset selects a subrange in a shared point buffer.
    /// The transform runs once per output vertex, including each closing vertex.
    /// A decoding error restores both vectors, but not side effects of the transform.
    pub fn append_paths_with_transform<T>(
        &self,
        points: &mut Vec<T>,
        offsets: &mut Vec<u32>,
        map: impl FnMut([i32; 2]) -> T,
    ) -> Result<()> {
        let before = (points.len(), offsets.len());
        match offsets.last() {
            None => offsets.push(u32::try_from(points.len()).map_err(|_| Error::OffsetOverflow)?),
            Some(&last) if last as usize != points.len() => return Err(Error::Geometry),
            _ => {}
        }
        let result =
            self.kind
                .map_paths(Input(&self.bytes), &mut (&mut *points, &mut *offsets), map);
        if result.is_err() {
            points.truncate(before.0);
            offsets.truncate(before.1);
        }
        result
    }

    /// Inclusive minimum and maximum in tile coordinates, without allocating.
    /// Validates the entire command stream. If the coordinates are also needed,
    /// use [`Self::decode_compact`] to obtain both in a single pass.
    pub fn bounds(&self) -> Result<([i32; 2], [i32; 2])> {
        self.map_with_bounds(&mut Vec::new(), |_| ())
    }

    /// Decode a single feature, computing its bounds while expanding deltas.
    /// A single path needs no offset allocation. For multiple features in
    /// shared buffers, use [`Self::append_paths_with_offsets`].
    pub fn decode_compact(&self) -> Result<CompactGeometry> {
        let mut out = CompactPaths::default();
        let (min, max) = self.map_with_bounds(&mut out, std::convert::identity)?;
        Ok(CompactGeometry {
            points: out.points.into_boxed_slice(),
            offsets: out.offsets.into_boxed_slice(),
            min,
            max,
        })
    }

    fn map_with_bounds<T>(
        &self,
        out: &mut impl Paths<T>,
        map: impl Fn([i32; 2]) -> T,
    ) -> Result<([i32; 2], [i32; 2])> {
        let mut min = [i32::MAX; 2];
        let mut max = [i32::MIN; 2];
        self.kind.map_paths(Input(&self.bytes), out, |p| {
            for axis in 0..2 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
            map(p)
        })?;
        Ok((min, max))
    }

    /// Expand coordinates directly into a vector per path, without a command
    /// buffer. Points each occupy one path and rings include the closing point.
    /// For a flat buffer shared by many features use [`Self::append_paths`].
    /// Both methods check the command sequence and reject coordinate overflow.
    #[inline(never)]
    pub fn decode_paths(&self) -> Result<Vec<Vec<[i32; 2]>>> {
        self.kind.decode_paths(&self.bytes)
    }

    /// Keep commands after dropping the input tile. Already-owned fragments
    /// are moved without copying.
    pub fn into_owned(self) -> GeometryRef<'static> {
        GeometryRef {
            kind: self.kind,
            bytes: Cow::Owned(self.bytes.into_owned()),
        }
    }
}

impl GeometryType {
    /// Decode packed commands previously obtained from [`FeatureRef::packed_commands`].
    pub fn decode_paths(self, commands: &[u8]) -> Result<Vec<Vec<[i32; 2]>>> {
        let mut paths = Vec::with_capacity(1);
        self.paths(commands, &mut paths)?;
        Ok(paths)
    }

    #[inline]
    fn paths(self, commands: &[u8], out: &mut impl Paths<[i32; 2]>) -> Result<()> {
        self.map_paths(Input(commands), out, std::convert::identity)
    }

    #[inline]
    fn map_paths<T>(
        self,
        mut src: impl Commands,
        out: &mut impl Paths<T>,
        mut map: impl FnMut([i32; 2]) -> T,
    ) -> Result<()> {
        let mut cursor = [0i32; 2];
        if src.remaining() == 0 || self == GeometryType::Unknown {
            return Err(Error::Geometry);
        }
        while src.remaining() != 0 {
            let start = src.word()?;
            if start & 7 != 1 || start >> 3 == 0 {
                return Err(Error::Geometry);
            }
            if self == GeometryType::Point {
                for _ in 0..start >> 3 {
                    let point = src.point(&mut cursor)?;
                    out.start(1).push(map(point));
                    out.finish()?;
                }
                continue;
            }
            if start != 9 {
                return Err(Error::Geometry);
            }
            let first = src.point(&mut cursor)?;
            let cmd = src.word()?;
            let n = (cmd >> 3) as usize;
            let polygon = self == GeometryType::Polygon;
            if cmd & 7 != 2 || n < 1 + usize::from(polygon) || n > src.remaining() / 2 {
                return Err(Error::Geometry);
            }
            let points = out.start(n + 1 + usize::from(polygon));
            points.push(map(first));
            let mut remaining = n;
            while remaining != 0 {
                // Two short vertices occupy exactly four single-byte varints.
                // Check both cumulative positions, even if the deltas cancel.
                if remaining >= 2
                    && let Some([x, y, u, v]) = src.short_pair()
                {
                    let delta = |d: u8| i32::from(d >> 1) ^ -i32::from(d & 1);
                    for (dx, dy) in [(x, y), (u, v)] {
                        Input::advance(&mut cursor, delta(dx), delta(dy))?;
                        points.push(map(cursor));
                    }
                    remaining -= 2;
                    continue;
                }
                remaining -= 1;
                let point = src.point(&mut cursor)?;
                points.push(map(point));
            }
            if polygon {
                if src.word()? != 15 {
                    return Err(Error::Geometry);
                }
                points.push(map(first));
            }
            out.finish()?;
        }
        Ok(())
    }
}

// Share the command grammar between packed varints and unpacked protobuf words.
trait Commands {
    /// Upper bound on the number of remaining words.
    fn remaining(&self) -> usize;
    fn word(&mut self) -> Result<u32>;
    fn point(&mut self, cursor: &mut [i32; 2]) -> Result<[i32; 2]>;
    fn short_pair(&mut self) -> Option<[u8; 4]> {
        None
    }
}

impl Commands for Input<'_> {
    fn remaining(&self) -> usize {
        self.0.len()
    }
    fn word(&mut self) -> Result<u32> {
        Input::word(self)
    }
    fn point(&mut self, cursor: &mut [i32; 2]) -> Result<[i32; 2]> {
        Input::point(self, cursor)
    }
    #[inline]
    fn short_pair(&mut self) -> Option<[u8; 4]> {
        if let [x, y, u, v, tail @ ..] = self.0
            && (x | y | u | v) < 128
        {
            self.0 = tail;
            Some([*x, *y, *u, *v])
        } else {
            None
        }
    }
}

impl Commands for &[u32] {
    fn remaining(&self) -> usize {
        self.len()
    }
    fn word(&mut self) -> Result<u32> {
        let (&word, tail) = self.split_first().ok_or(Error::Truncated)?;
        *self = tail;
        Ok(word)
    }
    fn point(&mut self, cursor: &mut [i32; 2]) -> Result<[i32; 2]> {
        use crate::geometry::unzigzag;
        Input::advance(cursor, unzigzag(self.word()?), unzigzag(self.word()?))
    }
}

impl Paths<[i32; 2]> for Vec<[i32; 2]> {
    fn start(&mut self, _: usize) -> &mut Vec<[i32; 2]> {
        self
    }
    fn finish(&mut self) -> Result<()> {
        Ok(())
    }
}

impl GeometryType {
    pub(crate) fn decode_point_words(words: &[u32]) -> Result<Vec<[i32; 2]>> {
        let mut points = Vec::new();
        Self::Point.map_paths(words, &mut points, std::convert::identity)?;
        Ok(points)
    }
    pub(crate) fn decode_path_words(self, words: &[u32]) -> Result<Vec<Vec<[i32; 2]>>> {
        let mut paths = Vec::new();
        self.map_paths(words, &mut paths, std::convert::identity)?;
        Ok(paths)
    }
}

#[inline]
fn unpack_tags(bytes: &[u8], out: &mut Vec<u32>) -> Result<()> {
    let mut src = Input(bytes);
    out.reserve(bytes.len());
    // A short key often references a value beyond the first 128 entries.
    while let [key, value, rest @ ..] = src.0 {
        if (key | value) < 128 {
            out.extend_from_slice(&[u32::from(*key), u32::from(*value)]);
            src.0 = rest;
        } else if *key < 128
            && let [high, tail @ ..] = rest
            && *high < 128
        {
            let index = u32::from(value & 127) | (u32::from(*high) << 7);
            out.extend_from_slice(&[u32::from(*key), index]);
            src.0 = tail;
        } else {
            let key = src.word()?;
            if src.0.is_empty() {
                return Err(Error::Tag);
            }
            out.extend_from_slice(&[key, src.word()?]);
        }
    }
    if !src.0.is_empty() {
        src.word()?;
        return Err(Error::Tag);
    }
    Ok(())
}

#[inline]
fn unpack(bytes: &[u8], out: &mut Vec<u32>) -> Result<()> {
    let mut src = Input(bytes);
    out.reserve(bytes.len());
    while let Some((&a, tail)) = src.0.split_first() {
        if a < 128 {
            out.push(u32::from(a));
            src.0 = tail;
        } else if let Some((&b, rest)) = tail.split_first()
            && b < 128
        {
            out.push(u32::from(a & 127) | (u32::from(b) << 7));
            src.0 = rest;
        } else {
            out.push(src.word()?);
        }
    }
    Ok(())
}

trait Paths<T> {
    fn start(&mut self, len: usize) -> &mut Vec<T>;
    fn finish(&mut self) -> Result<()>;
}
// A zero-sized element lets the decoder count vertices without allocating.
impl Paths<()> for Vec<()> {
    fn start(&mut self, _: usize) -> &mut Vec<()> {
        self
    }
    fn finish(&mut self) -> Result<()> {
        u32::try_from(self.len()).map_err(|_| Error::OffsetOverflow)?;
        Ok(())
    }
}

impl Paths<[i32; 2]> for (&mut Vec<[i32; 2]>, &mut Vec<usize>) {
    fn start(&mut self, len: usize) -> &mut Vec<[i32; 2]> {
        self.0.reserve(len);
        self.0
    }
    fn finish(&mut self) -> Result<()> {
        self.1.push(self.0.len());
        Ok(())
    }
}
impl<T> Paths<T> for (&mut Vec<T>, &mut Vec<u32>) {
    fn start(&mut self, len: usize) -> &mut Vec<T> {
        self.0.reserve(len);
        self.0
    }
    fn finish(&mut self) -> Result<()> {
        self.1
            .push(u32::try_from(self.0.len()).map_err(|_| Error::OffsetOverflow)?);
        Ok(())
    }
}
impl Paths<[i32; 2]> for Vec<Vec<[i32; 2]>> {
    fn start(&mut self, len: usize) -> &mut Vec<[i32; 2]> {
        let i = self.len();
        self.push(Vec::with_capacity(len));
        &mut self[i]
    }
    fn finish(&mut self) -> Result<()> {
        Ok(())
    }
}

/// Owned paths and inclusive tile-coordinate bounds of one nonempty feature.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompactGeometry {
    /// Coordinates in wire order, including closing vertices for polygon rings.
    pub points: Box<[[i32; 2]]>,
    /// Empty for one path. Otherwise starts at zero and ends at the point count.
    pub offsets: Box<[u32]>,
    /// Per-axis minimum.
    pub min: [i32; 2],
    /// Per-axis maximum.
    pub max: [i32; 2],
}

#[derive(Default)]
struct CompactPaths {
    points: Vec<[i32; 2]>,
    offsets: Vec<u32>,
}

impl Paths<[i32; 2]> for CompactPaths {
    fn start(&mut self, len: usize) -> &mut Vec<[i32; 2]> {
        if self.points.is_empty() {
            self.points.reserve_exact(len);
        } else {
            // Every decoded path contains a point. The previous finish()
            // checked that the first boundary fits in a u32.
            if self.offsets.is_empty() {
                self.offsets.extend([0, self.points.len() as u32]);
            }
            self.points.reserve(len);
        }
        &mut self.points
    }

    fn finish(&mut self) -> Result<()> {
        let end = u32::try_from(self.points.len()).map_err(|_| Error::OffsetOverflow)?;
        if !self.offsets.is_empty() {
            self.offsets.push(end);
        }
        Ok(())
    }
}
