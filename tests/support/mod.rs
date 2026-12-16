//! The generated prost types serve as the reference encoder and decoder.
#![allow(dead_code)]
pub mod prost_tile;

use prost::Message;
use tinymvt::vector_tile::{Tile, tile};

pub fn to_prost(t: &Tile) -> prost_tile::Tile {
    prost_tile::Tile {
        layers: t
            .layers
            .iter()
            .map(|l| prost_tile::tile::Layer {
                version: l.version,
                name: l.name.clone(),
                features: l
                    .features
                    .iter()
                    .map(|f| prost_tile::tile::Feature {
                        id: f.id,
                        tags: f.tags.clone(),
                        r#type: f.r#type,
                        geometry: f.geometry.clone(),
                    })
                    .collect(),
                keys: l.keys.clone(),
                values: l
                    .values
                    .iter()
                    .map(|v| prost_tile::tile::Value {
                        string_value: v.string_value.clone(),
                        float_value: v.float_value,
                        double_value: v.double_value,
                        int_value: v.int_value,
                        uint_value: v.uint_value,
                        sint_value: v.sint_value,
                        bool_value: v.bool_value,
                    })
                    .collect(),
                extent: l.extent,
            })
            .collect(),
    }
}

pub fn from_prost(t: prost_tile::Tile) -> Tile {
    Tile {
        layers: t
            .layers
            .into_iter()
            .map(|l| tile::Layer {
                version: l.version,
                name: l.name,
                features: l
                    .features
                    .into_iter()
                    .map(|f| tile::Feature {
                        id: f.id,
                        tags: f.tags,
                        r#type: f.r#type,
                        geometry: f.geometry,
                    })
                    .collect(),
                keys: l.keys,
                values: l
                    .values
                    .into_iter()
                    .map(|v| tile::Value {
                        string_value: v.string_value,
                        float_value: v.float_value,
                        double_value: v.double_value,
                        int_value: v.int_value,
                        uint_value: v.uint_value,
                        sint_value: v.sint_value,
                        bool_value: v.bool_value,
                    })
                    .collect(),
                extent: l.extent,
            })
            .collect(),
    }
}

/// Bytes written by prost for the same messages.
pub fn reference_encode(t: &Tile) -> Vec<u8> {
    to_prost(t).encode_to_vec()
}

/// Messages read by prost, or None where prost rejects the input.
pub fn reference_decode(data: &[u8]) -> Option<Tile> {
    prost_tile::Tile::decode(data).ok().map(from_prost)
}
