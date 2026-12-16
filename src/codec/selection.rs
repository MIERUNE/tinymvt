use super::{Error, GeometryRef, LayerEntry, LayerRef};
use std::ops::Range;

impl<'a> LayerEntry<'a> {
    /// Like [`Self::decode_into`], retaining only selected dictionary keys and
    /// referenced values. The predicate runs once per key. The output keys
    /// follow dictionary order and values follow first use. All tag indices
    /// are validated, including skipped ones. The original dictionaries are
    /// parsed before projection. Only the selected entries reach the caller.
    /// On error, tags are cleared. Earlier callbacks may already have run.
    ///
    /// Retain all keys for dynamic attribute access, and include keys needed
    /// for feature IDs or other source processing when projecting a style.
    ///
    /// ```
    /// # fn roads(data: &[u8]) -> Result<(), tinymvt::codec::Error> {
    /// use tinymvt::codec::{GeometryBuffer, TileRef, ValueRef};
    /// let mut tags = Vec::new();
    /// let mut buffer = GeometryBuffer::default();
    /// TileRef::visit_layers(data, |entry| {
    ///     if entry.name != "transportation" { return Ok(()); }
    ///     let layer = entry.decode_selected(
    ///         &mut tags,
    ///         |key| key == "class",
    ///         |id, geometry, range| Ok((id, geometry, range)),
    ///     )?;
    ///     for (id, geometry, range) in layer.features {
    ///         if tags[range].chunks_exact(2).any(|pair|
    ///             layer.values[pair[1] as usize] == ValueRef::String("primary")
    ///         ) {
    ///             let index = buffer.push(&geometry)?;
    ///             println!("{id:?} has {} paths", buffer.get(index).unwrap().len());
    ///         }
    ///     }
    ///     Ok(())
    /// })
    /// # }
    /// ```
    pub fn decode_selected<F>(
        self,
        tags: &mut Vec<u32>,
        keep: impl FnMut(&str) -> bool,
        map: impl FnMut(Option<u64>, GeometryRef<'a>, Range<usize>) -> Result<F, Error>,
    ) -> Result<LayerRef<'a, F>, Error> {
        self.project::<F, false>(tags, keep, map)
    }

    /// Like [`Self::decode_selected`], but parse each value on first retained use.
    /// Unused value payloads (including their UTF-8) are **not validated**.
    /// Layer framing, key strings and all tag indices are still checked.
    /// Use [`Self::decode_selected`] when validating the full dictionary.
    pub fn decode_selected_lazy_values<F>(
        self,
        tags: &mut Vec<u32>,
        keep: impl FnMut(&str) -> bool,
        map: impl FnMut(Option<u64>, GeometryRef<'a>, Range<usize>) -> Result<F, Error>,
    ) -> Result<LayerRef<'a, F>, Error> {
        self.project::<F, true>(tags, keep, map)
    }

    fn project<F, const LAZY: bool>(
        self,
        tags: &mut Vec<u32>,
        mut keep: impl FnMut(&str) -> bool,
        mut map: impl FnMut(Option<u64>, GeometryRef<'a>, Range<usize>) -> Result<F, Error>,
    ) -> Result<LayerRef<'a, F>, Error> {
        tags.clear();
        let result = (|| {
            let mut raw = Vec::new();
            let LayerRef {
                name,
                version,
                extent,
                keys,
                values,
                features,
            } = if LAZY {
                self.read_layer(Ok, |_, bytes| {
                    raw.push(bytes);
                    Ok(())
                })?
            } else {
                self.decode()?
            };
            let mut output = LayerRef {
                name,
                version,
                extent,
                keys: Vec::new(),
                values: Vec::new(),
                features: Vec::with_capacity(features.len()),
            };
            let key_ids: Vec<_> = keys
                .into_iter()
                .map(|k| {
                    if !keep(k) {
                        return u32::MAX;
                    }
                    let id = output.keys.len() as u32;
                    output.keys.push(k);
                    id
                })
                .collect();
            let mut value_ids = vec![u32::MAX; if LAZY { raw.len() } else { values.len() }];
            for f in features {
                let start = tags.len();
                f.visit_indices(|k, v| {
                    let key = *key_ids.get(k as usize).ok_or(Error::Tag)?;
                    let slot = value_ids.get_mut(v as usize).ok_or(Error::Tag)?;
                    if key != u32::MAX {
                        if *slot == u32::MAX {
                            *slot = output.values.len() as u32;
                            output.values.push(if LAZY {
                                super::ValueRef::from_bytes(raw[v as usize])?
                            } else {
                                values[v as usize]
                            });
                        }
                        tags.extend([key, *slot]);
                    }
                    Ok(())
                })?;
                output
                    .features
                    .push(map(f.id, f.into_geometry(), start..tags.len())?);
            }
            Ok(output)
        })();
        if result.is_err() {
            tags.clear();
        }
        result
    }
}
