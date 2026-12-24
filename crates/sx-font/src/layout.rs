//! What `GSUB` and `GPOS` have in common: features, lookups, coverage and
//! glyph classes.

use crate::read::{be16, follow16, records, u16_at, u32_at, Reader};

/// The list of lookups of a layout table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lookups<'a> {
    list: &'a [u8],
    offsets: &'a [[u8; 2]],
    /// The lookup type that only points elsewhere (32-bit offsets).
    extension: u16,
}

impl<'a> Lookups<'a> {
    pub fn read(table: &'a [u8], extension: u16) -> Option<Self> {
        let list = follow16(table, 8)?;
        Some(Self { list, offsets: records(list, 2, usize::from(u16_at(list, 0)?))?, extension })
    }

    pub fn count(&self) -> usize {
        self.offsets.len()
    }

    /// The subtables of lookup number `index`, if it is of type `kind`.
    pub fn subtables(&self, index: usize, kind: u16) -> impl Iterator<Item = &'a [u8]> {
        let extension = self.extension;
        let lookup = self.offsets.get(index).and_then(|offset| self.list.get(usize::from(be16(offset))..));
        let read = lookup.and_then(|lookup| {
            let mut reader = Reader::new(lookup);
            let (own, _, count) = (reader.u16()?, reader.u16()?, reader.u16()?);
            Some((lookup, own, reader.records::<2>(usize::from(count))?))
        });
        let (lookup, own, offsets) = read.unwrap_or((&[], 0, &[]));
        offsets.iter().filter_map(move |offset| {
            let subtable = lookup.get(usize::from(be16(offset))..)?;
            if own != extension {
                return (own == kind).then_some(subtable);
            }
            u16_at(subtable, 2).filter(|actual| *actual == kind)?;
            subtable.get(u32_at(subtable, 4)? as usize..)
        })
    }
}

/// Numbers of the lookups used by any feature with this tag, in the order
/// they apply, whatever script or language it is listed for.
pub(crate) fn feature_lookups(table: &[u8], tag: &[u8; 4]) -> Vec<usize> {
    let mut lookups = Vec::new();
    let features = follow16(table, 6).unwrap_or(&[]);
    let count = u16_at(features, 0).map_or(0, usize::from);
    for record in records::<6>(features, 2, count).unwrap_or(&[]) {
        if !record.starts_with(tag) {
            continue;
        }
        let Some(feature) = u16_at(record, 4).and_then(|offset| features.get(usize::from(offset)..)) else { continue };
        let count = u16_at(feature, 2).map_or(0, usize::from);
        lookups.extend(records::<2>(feature, 4, count).unwrap_or(&[]).iter().map(|index| usize::from(be16(index))));
        // Scripts share their lookups; keep the list short as it grows.
        lookups.sort_unstable();
        lookups.dedup();
    }
    lookups
}

/// The glyphs a subtable applies to, each with its number in that list.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Coverage<'a> {
    Glyphs(&'a [[u8; 2]]),
    /// First glyph, last glyph, number of the first.
    Ranges(&'a [[u8; 6]]),
}

impl<'a> Coverage<'a> {
    pub fn read(table: &'a [u8]) -> Option<Self> {
        let count = usize::from(u16_at(table, 2)?);
        match u16_at(table, 0)? {
            1 => records(table, 4, count).map(Self::Glyphs),
            2 => records(table, 4, count).map(Self::Ranges),
            _ => None,
        }
    }

    pub fn index(&self, glyph: u16) -> Option<usize> {
        match self {
            Self::Glyphs(glyphs) => glyphs.binary_search_by_key(&glyph, be16).ok(),
            Self::Ranges(ranges) => {
                let (start, first) = range_value(ranges, glyph)?;
                Some(usize::from(first).saturating_add(usize::from(glyph.saturating_sub(start))))
            }
        }
    }

    /// All glyphs in order.
    pub fn glyphs(&self) -> impl Iterator<Item = u16> + 'a {
        let (glyphs, ranges): (&[_], &[_]) = match self {
            Self::Glyphs(glyphs) => (glyphs, &[]),
            Self::Ranges(ranges) => (&[], ranges),
        };
        glyphs.iter().map(be16).chain(ranges.iter().flat_map(|range| {
            let mut range = Reader::new(range);
            range.u16().unwrap_or(1)..=range.u16().unwrap_or(0)
        }))
    }
}

/// The class of a glyph; 0 unless the table says otherwise.
pub(crate) fn class_of(table: &[u8], glyph: u16) -> u16 {
    let class = || match u16_at(table, 0)? {
        1 => {
            let index = glyph.checked_sub(u16_at(table, 2)?)?;
            records::<2>(table, 6, usize::from(u16_at(table, 4)?))?.get(usize::from(index)).map(be16)
        }
        2 => range_value(records(table, 4, usize::from(u16_at(table, 2)?))?, glyph).map(|(_, class)| class),
        _ => None,
    };
    class().unwrap_or(0)
}

/// The range (first glyph, last glyph, value) with `glyph` in it: its first
/// glyph and its value.
fn range_value(ranges: &[[u8; 6]], glyph: u16) -> Option<(u16, u16)> {
    let last = |range: &[u8; 6]| u16_at(range, 2).unwrap_or(u16::MAX);
    let mut range = Reader::new(ranges.get(ranges.partition_point(|range| last(range) < glyph))?);
    let (start, _, value) = (range.u16()?, range.u16()?, range.u16()?);
    (start <= glyph).then_some((start, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_be_bytes()).collect()
    }

    #[test]
    fn coverage_and_classes_in_both_formats() {
        let list = words(&[1, 3, 4, 7, 9]);
        let ranges = words(&[2, 2, 4, 6, 0, 10, 10, 3]);
        let list = Coverage::read(&list).unwrap();
        let ranges = Coverage::read(&ranges).unwrap();
        assert_eq!([list.index(7), list.index(8)], [Some(1), None]);
        assert_eq!([ranges.index(6), ranges.index(10), ranges.index(8)], [Some(2), Some(3), None]);
        assert_eq!(list.glyphs().collect::<Vec<_>>(), [4, 7, 9]);
        assert_eq!(ranges.glyphs().collect::<Vec<_>>(), [4, 5, 6, 10]);
        assert!(Coverage::read(&words(&[1, 3, 4])).is_none());

        let list = words(&[1, 5, 2, 8, 9]);
        let ranges = words(&[2, 1, 5, 7, 3]);
        assert_eq!([class_of(&list, 6), class_of(&list, 7), class_of(&list, 4)], [9, 0, 0]);
        assert_eq!([class_of(&ranges, 7), class_of(&ranges, 8), class_of(&[], 1)], [3, 0, 0]);
    }
}
