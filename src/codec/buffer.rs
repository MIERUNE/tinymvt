use super::{Error, GeometryRef};

/// Tile coordinates in three contiguous arrays. Each push stores one feature
/// and returns its index. Paths are in wire order, including polygon closure.
/// Indices remain valid until [`Self::clear`].
#[derive(Debug, Default)]
pub struct GeometryBuffer {
    points: Vec<[i32; 2]>,
    paths: Vec<u32>,
    features: Vec<usize>,
}

impl GeometryBuffer {
    /// Append a geometry. A decoding error leaves all previous features intact.
    pub fn push(&mut self, geometry: &GeometryRef<'_>) -> Result<usize, Error> {
        geometry.append_paths_with_offsets(&mut self.points, &mut self.paths)?;
        let index = self.len();
        self.features.push(self.paths.len() - 1);
        Ok(index)
    }

    /// Borrow each path of a feature without allocating a vector of slices.
    pub fn get(&self, index: usize) -> Option<impl ExactSizeIterator<Item = &[[i32; 2]]>> {
        let (points, offsets) = self.feature_parts(index)?;
        Some(
            offsets
                .windows(2)
                .map(move |pair| &points[pair[0] as usize..pair[1] as usize]),
        )
    }

    /// Borrow the full coordinate buffer and this feature's absolute path offsets.
    /// Adjacent features share one boundary. The offsets include both endpoints.
    pub fn feature_parts(&self, index: usize) -> Option<(&[[i32; 2]], &[u32])> {
        let end = *self.features.get(index)?;
        let start = previous(&self.features, index);
        Some((&self.points, &self.paths[start..=end]))
    }

    /// Number of stored features.
    pub fn len(&self) -> usize {
        self.features.len()
    }

    /// Whether there are no stored features.
    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }

    /// Drop all features, keeping storage for the next tile.
    pub fn clear(&mut self) {
        self.points.clear();
        self.paths.clear();
        self.features.clear();
    }
}

fn previous(ends: &[usize], i: usize) -> usize {
    if i == 0 { 0 } else { ends[i - 1] }
}
