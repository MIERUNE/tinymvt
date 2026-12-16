//! Tile ID based on Hilbert curve (compliant with PMTiles)

use crate::TileZXY;

/// Decode a tile ID at zoom 0 through 31.
///
/// # Panics
/// Panics for IDs beyond zoom 31. Use [checked_hilbert_to_zxy] for untrusted IDs.
#[inline]
pub fn hilbert_to_zxy(id: u64) -> TileZXY {
    checked_hilbert_to_zxy(id).expect("tile ID exceeds zoom 31")
}

/// Decode a tile ID, returning `None` for IDs beyond zoom 31.
#[inline]
pub fn checked_hilbert_to_zxy(id: u64) -> Option<TileZXY> {
    // Zoom 32 starts at (4^32 - 1) / 3.
    if id >= u64::MAX / 3 {
        return None;
    }
    let z = (((u64::BITS - (3 * id + 1).leading_zeros()) - 1) / 2) as u8;
    let acc = ((1 << (z * 2)) - 1) / 3;
    let mut pos = id - acc;
    let (x, y) = (0..z).fold((0, 0), |(x, y), a| {
        let s = 1u32 << a;
        let rx = s & (pos as u32 >> 1);
        let ry = s & (pos as u32 ^ rx);
        let (x, y) = rotate(s, x, y, rx, ry);
        pos >>= 1;
        (x + rx, y + ry)
    });
    Some((z, x, y))
}

/// Encode a tile coordinate as a Hilbert tile ID.
///
/// # Panics
/// Panics if `z > 31` or either coordinate is outside `0..2^z`.
/// Use [checked_zxy_to_hilbert] for coordinates that may be outside the grid.
#[inline]
pub fn zxy_to_hilbert(z: u8, x: u32, y: u32) -> u64 {
    checked_zxy_to_hilbert(z, x, y).expect("tile coordinate outside zoom 0..=31 grid")
}

/// Encode a tile coordinate, returning `None` outside the grid at zoom 0 through 31.
#[inline]
pub fn checked_zxy_to_hilbert(z: u8, mut x: u32, mut y: u32) -> Option<u64> {
    let side = 1u32.checked_shl(z.into())?;
    if x >= side || y >= side {
        return None;
    }
    let acc = ((1 << (z * 2)) - 1) / 3;
    Some((0..z).rev().fold(acc, |acc, a| {
        let s = 1 << a;
        let rx = s & x;
        let ry = s & y;
        (x, y) = rotate(s, x, y, rx, ry);
        acc + ((((3 * rx) ^ ry) as u64) << a)
    }))
}

#[inline]
const fn rotate(n: u32, mut x: u32, mut y: u32, rx: u32, ry: u32) -> (u32, u32) {
    if ry == 0 {
        if rx != 0 {
            x = (n - 1).wrapping_sub(x);
            y = (n - 1).wrapping_sub(y);
        }
        (x, y) = (y, x)
    }
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_boundaries() {
        for z in 0..=31 {
            let side = 1u32 << z;
            for x in [0, side - 1] {
                for y in [0, side - 1] {
                    let id = checked_zxy_to_hilbert(z, x, y).unwrap();
                    assert_eq!(checked_hilbert_to_zxy(id), Some((z, x, y)));
                }
            }
            assert_eq!(checked_zxy_to_hilbert(z, side, 0), None);
            assert_eq!(checked_zxy_to_hilbert(z, 0, side), None);
        }
        assert_eq!(checked_zxy_to_hilbert(32, 0, 0), None);
        assert_eq!(checked_zxy_to_hilbert(u8::MAX, 0, 0), None);
        assert_eq!(checked_hilbert_to_zxy(u64::MAX / 3), None);
        assert_eq!(checked_hilbert_to_zxy(u64::MAX), None);
        let last = u64::MAX / 3 - 1;
        let (z, x, y) = hilbert_to_zxy(last);
        assert_eq!(zxy_to_hilbert(z, x, y), last);
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn reject_invalid_coordinate() {
        zxy_to_hilbert(2, 4, 2);
    }

    #[test]
    #[should_panic(expected = "exceeds")]
    fn reject_invalid_id() {
        hilbert_to_zxy(u64::MAX);
    }

    #[test]
    fn roundtrip() {
        let fixture = vec![
            // ((x, y, z), expected_tile_id)
            //
            // z = 0
            ((0, 0, 0), 0),
            // z = 1
            ((1, 0, 0), 1),
            ((1, 0, 1), 2),
            ((1, 1, 1), 3),
            ((1, 1, 0), 4),
            // z = 2
            ((2, 0, 1), 8),
            ((2, 1, 1), 7),
            ((2, 2, 0), 19),
            ((2, 3, 3), 15),
            ((2, 3, 2), 16),
            // z= 3
            ((3, 0, 0), 21),
            ((3, 7, 0), 84),
            // z = 4
            ((4, 0, 0), 85),
            ((4, 15, 0), 340),
            // z = 18 (tileId exceeds u32)
            ((18, 1, 1), 22906492247),
            // z = 31
            ((31, 100, 100), 1537228672809139573),
        ];

        for ((z, x, y), expected_tile_id) in fixture {
            let tile_id = zxy_to_hilbert(z, x, y);
            assert_eq!(tile_id, expected_tile_id);
            assert_eq!(hilbert_to_zxy(tile_id), (z, x, y));
        }
    }
}
