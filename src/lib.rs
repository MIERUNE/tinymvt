//! Read uncompressed MVT layers and their dictionaries without copying strings.
//! Use [`codec::TileRef::select`] for lazy access, or [`codec::LayerEntry::decode_into`]
//! to build a shared tag table for a whole layer.
//!
//! Owned messages in [`vector_tile`] are read with [`vector_tile::Tile::decode`]
//! and written with [`codec::encode_into`]. Neither depends on a protobuf library.
#![forbid(unsafe_code)]

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

pub mod geometry;
pub mod tag;
pub mod tileid;
pub mod vector_tile;
pub mod webmercator;

/// Tile coordinate in (z, x, y) format.
pub type TileZXY = (u8, u32, u32);

/// Borrowed tile reader and direct protobuf writer.
pub mod codec;
