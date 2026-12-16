//! Owned MVT messages from `vector_tile.proto` (specification 2.1).
//!
//! The types keep the field names and accessors of the earlier generated
//! protobuf code. [`Tile::encode_to_vec`] and [`crate::codec::encode_into`]
//! write them; [`Tile::decode`] reads an uncompressed tile with proto2
//! semantics: optional fields keep presence, the last occurrence of a scalar
//! wins, repeated numbers may be packed or not, and unknown fields are skipped.
//! Required fields are not enforced. A missing layer version reads as 1.
use crate::codec::Error;

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Tile {
    pub layers: Vec<tile::Layer>,
}

impl Tile {
    /// Encode to a new buffer. See [`crate::codec::encode_into`] to reuse one.
    pub fn encode_to_vec(&self) -> Vec<u8> {
        let mut out = Vec::new();
        crate::codec::encode_into(self, &mut out);
        out
    }

    /// Decode an uncompressed tile into owned messages.
    pub fn decode(data: &[u8]) -> Result<Self> {
        let mut tile = Tile::default();
        let mut input = Input(data);
        while let Some((field, wire)) = input.key()? {
            match (field, wire) {
                (3, 2) => tile.layers.push(tile::Layer::decode(input.bytes()?)?),
                (3, _) => return Err(Error::Field),
                _ => input.skip(field, wire)?,
            }
        }
        Ok(tile)
    }
}

/// Nested message and enum types in `Tile`.
pub mod tile {
    use super::{Input, Result};
    use crate::codec::Error;

    /// A dictionary value. A valid value has exactly one field set.
    #[derive(Clone, PartialEq, Debug, Default)]
    pub struct Value {
        pub string_value: Option<String>,
        pub float_value: Option<f32>,
        pub double_value: Option<f64>,
        pub int_value: Option<i64>,
        pub uint_value: Option<u64>,
        pub sint_value: Option<i64>,
        pub bool_value: Option<bool>,
    }

    /// Tags hold key and value index pairs. Geometry holds commands and zigzag parameters.
    #[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
    pub struct Feature {
        pub id: Option<u64>,
        pub tags: Vec<u32>,
        /// A [`GeometryType`] as its wire number. Unknown numbers are kept.
        pub r#type: Option<i32>,
        pub geometry: Vec<u32>,
    }

    #[derive(Clone, PartialEq, Debug)]
    pub struct Layer {
        pub version: u32,
        pub name: String,
        pub features: Vec<Feature>,
        pub keys: Vec<String>,
        pub values: Vec<Value>,
        /// Use [`Layer::extent`] for the specification's default of 4096.
        pub extent: Option<u32>,
    }

    impl Default for Layer {
        fn default() -> Self {
            Self {
                version: 1,
                name: String::new(),
                features: Vec::new(),
                keys: Vec::new(),
                values: Vec::new(),
                extent: None,
            }
        }
    }

    /// MVT geometry type shared by borrowed features and owned messages.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
    #[repr(i32)]
    pub enum GeometryType {
        #[default]
        Unknown = 0,
        Point = 1,
        LineString = 2,
        Polygon = 3,
    }

    impl GeometryType {
        /// The enum value name in `vector_tile.proto`.
        pub fn as_str_name(&self) -> &'static str {
            match self {
                Self::Unknown => "UNKNOWN",
                Self::Point => "POINT",
                Self::LineString => "LINESTRING",
                Self::Polygon => "POLYGON",
            }
        }
        /// Read an enum value name in `vector_tile.proto`.
        pub fn from_str_name(value: &str) -> Option<Self> {
            match value {
                "UNKNOWN" => Some(Self::Unknown),
                "POINT" => Some(Self::Point),
                "LINESTRING" => Some(Self::LineString),
                "POLYGON" => Some(Self::Polygon),
                _ => None,
            }
        }
        pub fn is_valid(value: i32) -> bool {
            Self::try_from(value).is_ok()
        }
    }

    impl TryFrom<i32> for GeometryType {
        type Error = Error;
        fn try_from(value: i32) -> Result<Self> {
            match value {
                0 => Ok(Self::Unknown),
                1 => Ok(Self::Point),
                2 => Ok(Self::LineString),
                3 => Ok(Self::Polygon),
                _ => Err(Error::Geometry),
            }
        }
    }

    impl From<GeometryType> for i32 {
        fn from(value: GeometryType) -> Self {
            value as i32
        }
    }

    // Accessors return the protobuf default for an absent field.
    impl Value {
        pub fn string_value(&self) -> &str {
            self.string_value.as_deref().unwrap_or_default()
        }
        pub fn float_value(&self) -> f32 {
            self.float_value.unwrap_or_default()
        }
        pub fn double_value(&self) -> f64 {
            self.double_value.unwrap_or_default()
        }
        pub fn int_value(&self) -> i64 {
            self.int_value.unwrap_or_default()
        }
        pub fn uint_value(&self) -> u64 {
            self.uint_value.unwrap_or_default()
        }
        pub fn sint_value(&self) -> i64 {
            self.sint_value.unwrap_or_default()
        }
        pub fn bool_value(&self) -> bool {
            self.bool_value.unwrap_or_default()
        }

        fn decode(data: &[u8]) -> Result<Self> {
            let mut v = Value::default();
            let mut input = Input(data);
            while let Some((field, wire)) = input.key()? {
                match (field, wire) {
                    (1, 2) => v.string_value = Some(input.string()?),
                    (2, 5) => v.float_value = Some(f32::from_le_bytes(input.fixed()?)),
                    (3, 1) => v.double_value = Some(f64::from_le_bytes(input.fixed()?)),
                    (4, 0) => v.int_value = Some(input.varint()? as i64),
                    (5, 0) => v.uint_value = Some(input.varint()?),
                    (6, 0) => {
                        let n = input.varint()?;
                        v.sint_value = Some((n >> 1) as i64 ^ -((n & 1) as i64))
                    }
                    (7, 0) => v.bool_value = Some(input.varint()? != 0),
                    (1..=7, _) => return Err(Error::Field),
                    _ => input.skip(field, wire)?,
                }
            }
            Ok(v)
        }
    }

    impl Feature {
        pub fn id(&self) -> u64 {
            self.id.unwrap_or_default()
        }
        /// The geometry type, or `Unknown` when the field is absent or not a known value.
        pub fn r#type(&self) -> GeometryType {
            self.r#type
                .and_then(|t| GeometryType::try_from(t).ok())
                .unwrap_or_default()
        }
        pub fn set_type(&mut self, value: GeometryType) {
            self.r#type = Some(value.into())
        }

        fn decode(data: &[u8]) -> Result<Self> {
            let mut f = Feature::default();
            let mut input = Input(data);
            while let Some((field, wire)) = input.key()? {
                match (field, wire) {
                    (1, 0) => f.id = Some(input.varint()?),
                    (2, _) => input.repeated(wire, &mut f.tags)?,
                    (3, 0) => f.r#type = Some(input.varint()? as i32),
                    (4, _) => input.repeated(wire, &mut f.geometry)?,
                    (1 | 3, _) => return Err(Error::Field),
                    _ => input.skip(field, wire)?,
                }
            }
            Ok(f)
        }
    }

    impl Layer {
        pub fn extent(&self) -> u32 {
            self.extent.unwrap_or(4096)
        }

        pub(super) fn decode(data: &[u8]) -> Result<Self> {
            let mut layer = Layer::default();
            let mut input = Input(data);
            while let Some((field, wire)) = input.key()? {
                match (field, wire) {
                    (15, 0) => layer.version = input.varint()? as u32,
                    (1, 2) => layer.name = input.string()?,
                    (2, 2) => layer.features.push(Feature::decode(input.bytes()?)?),
                    (3, 2) => layer.keys.push(input.string()?),
                    (4, 2) => layer.values.push(Value::decode(input.bytes()?)?),
                    (5, 0) => layer.extent = Some(input.varint()? as u32),
                    (1..=5 | 15, _) => return Err(Error::Field),
                    _ => input.skip(field, wire)?,
                }
            }
            Ok(layer)
        }
    }
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn varint(&mut self) -> Result<u64> {
        let mut value = 0u64;
        for (i, &byte) in self.0.iter().enumerate().take(10) {
            // The tenth byte may only contribute the top bit.
            if i == 9 && byte > 1 {
                return Err(Error::Varint);
            }
            value |= u64::from(byte & 127) << (7 * i);
            if byte < 128 {
                self.0 = &self.0[i + 1..];
                return Ok(value);
            }
        }
        Err(if self.0.len() < 10 {
            Error::Truncated
        } else {
            Error::Varint
        })
    }
    fn key(&mut self) -> Result<Option<(u32, u8)>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let key = u32::try_from(self.varint()?).map_err(|_| Error::Field)?;
        let field = key >> 3;
        if field == 0 {
            return Err(Error::Field);
        }
        Ok(Some((field, (key & 7) as u8)))
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.0.len() {
            return Err(Error::Truncated);
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }
    fn bytes(&mut self) -> Result<&'a [u8]> {
        let n = usize::try_from(self.varint()?).map_err(|_| Error::Truncated)?;
        self.take(n)
    }
    fn string(&mut self) -> Result<String> {
        let bytes = self.bytes()?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Error::Utf8)
    }
    fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("taken length"))
    }
    // uint32 fields keep the low 32 bits of the varint, as protobuf does.
    fn repeated(&mut self, wire: u8, out: &mut Vec<u32>) -> Result<()> {
        match wire {
            0 => out.push(self.varint()? as u32),
            2 => {
                let mut packed = Input(self.bytes()?);
                while !packed.0.is_empty() {
                    out.push(packed.varint()? as u32);
                }
            }
            _ => return Err(Error::Field),
        }
        Ok(())
    }
    fn skip(&mut self, field: u32, wire: u8) -> Result<()> {
        self.skip_nested(wire, field, 0)
    }
    // A group must end with the end-group key of its own field, within the
    // nesting limit of protobuf decoders.
    fn skip_nested(&mut self, wire: u8, field: u32, depth: u32) -> Result<()> {
        match wire {
            0 => {
                self.varint()?;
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
            3 if depth < 100 => loop {
                match self.key()?.ok_or(Error::Truncated)? {
                    (f, 4) if f == field => break,
                    (_, 4) => return Err(Error::Field),
                    (f, w) => self.skip_nested(w, f, depth + 1)?,
                }
            },
            _ => return Err(Error::Field),
        }
        Ok(())
    }
}
