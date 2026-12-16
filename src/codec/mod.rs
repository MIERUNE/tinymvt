//! Borrowed access to uncompressed MVT bytes. Tags and coordinates are decoded on demand.
//!
//! Use [`TileRef::index`](crate::codec::TileRef::index) for layer names, [`TileRef::select`](crate::codec::TileRef::select) for a subset of layers,
//! or [`TileRef::parse`](crate::codec::TileRef::parse) to read all feature headers. Parsing is lazy and does not
//! validate skipped data. This reader expects MVT v1 or v2 with a unique name
//! field per layer. A ring is returned in wire order without winding checks
//! or grouping into multipolygons.
//!
//! ```
//! use tinymvt::codec::{Error, TileRef};
//!
//! fn read_roads(data: &[u8]) -> Result<usize, Error> {
//!     let tile = TileRef::select(data, |name| name == "roads")?;
//!     let (mut points, mut ends) = (Vec::new(), Vec::new());
//!     for layer in &tile.layers {
//!         for feature in &layer.features {
//!             let mut has_class = false;
//!             feature.visit_tags(layer, |key, _| {
//!                 has_class |= layer.keys[key as usize] == "class";
//!             })?;
//!             if has_class {
//!                 feature.append_paths(&mut points, &mut ends)?;
//!             }
//!         }
//!     }
//!     Ok(ends.len())
//! }
//! ```
//!
//! To write a tile, build a [`crate::vector_tile::Tile`] and call [`encode_into`](crate::codec::encode_into)
//! with a reusable byte buffer.
#![forbid(unsafe_code)]

mod buffer;
mod reader;
mod selection;
mod writer;
pub use crate::vector_tile::tile::GeometryType;
pub use buffer::GeometryBuffer;
pub use reader::{
    CompactGeometry, FeatureRef, GeometryRef, LayerEntry, LayerRef, TileRef, ValueRef,
};
pub use writer::{LayerWriter, TileWriter, encode_into};

/// Malformed wire data or an invalid MVT field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    Truncated,
    Varint,
    Field,
    Utf8,
    Layer,
    Tag,
    Geometry,
    CoordinateOverflow,
    OffsetOverflow,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Truncated => "unexpected end of protobuf input",
            Self::Varint => "varint exceeds its integer range",
            Self::Field => "invalid field number or unsupported wire type",
            Self::Utf8 => "invalid UTF-8 string",
            Self::Layer => "missing layer name, unsupported version or invalid extent",
            Self::Tag => "incomplete tag pair or invalid dictionary index",
            Self::Geometry => "invalid geometry command sequence",
            Self::OffsetOverflow => "coordinate count exceeds u32 range",
            Self::CoordinateOverflow => "coordinate exceeds i32 range",
        })
    }
}
impl std::error::Error for Error {}
