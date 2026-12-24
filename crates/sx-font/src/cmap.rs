//! `cmap`: which glyph stands for a character.

use crate::read::{be16, i16_at, records, u16_at, u32_at, Reader, Span};
use crate::GlyphId;

/// The Unicode subtables of a font, in the font's order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Cmap {
    subtables: Vec<Subtable>,
}

/// One subtable: where its bytes are, and where the arrays lie in them.
#[derive(Debug, Clone, Copy)]
struct Subtable {
    table: Span,
    format: Format,
}

#[derive(Debug, Clone, Copy)]
enum Format {
    /// 0: a byte per character.
    Bytes,
    /// 4: segments of 16-bit characters.
    Segments { count: usize },
    /// 6 and 10: consecutive characters.
    Array { first: u32, at: usize, count: usize },
    /// 12 (`run`: glyphs count up with the characters) and 13 (all
    /// characters of a group have one glyph).
    Groups { count: usize, run: bool },
}

impl Cmap {
    pub fn read(data: &[u8], cmap: Span) -> Option<Self> {
        let table = cmap.of(data);
        let count = usize::from(u16_at(table, 2)?);
        let mut subtables = Vec::new();
        for record in records::<8>(table, 4, count)? {
            let mut record = Reader::new(record);
            let (platform, encoding, offset) = (record.u16()?, record.u16()?, record.offset32()?);
            // Fonts often list one subtable under two encodings.
            let table = Span { start: cmap.start.saturating_add(offset), end: cmap.end };
            if subtables.iter().any(|known: &Subtable| known.table == table) {
                continue;
            }
            let Some(format) = Format::read(table.of(data)) else { continue };
            let is_unicode = match (platform, encoding) {
                (0, _) | (3, 1) => true,
                (3, 10) => matches!(format, Format::Groups { .. }),
                _ => false,
            };
            if is_unicode {
                subtables.push(Subtable { table, format });
            }
        }
        Some(Self { subtables })
    }

    /// The glyph of the first subtable that has one.
    #[inline]
    pub fn glyph(&self, data: &[u8], ch: char) -> Option<GlyphId> {
        self.subtables.iter().find_map(|subtable| {
            let glyph = subtable.format.glyph(subtable.table.of(data), u32::from(ch))?;
            (glyph != 0).then_some(GlyphId(glyph))
        })
    }
}

impl Format {
    fn read(table: &[u8]) -> Option<Self> {
        let format = match u16_at(table, 0)? {
            0 => {
                records::<1>(table, 6, 256)?;
                Self::Bytes
            }
            4 => {
                let count = usize::from(u16_at(table, 6)? / 2);
                Segments::of(table, count).filter(|_| count > 0)?;
                Self::Segments { count }
            }
            6 => {
                let count = usize::from(u16_at(table, 8)?);
                records::<2>(table, 10, count)?;
                Self::Array { first: u32::from(u16_at(table, 6)?), at: 10, count }
            }
            10 => {
                let count = u32_at(table, 16)? as usize;
                records::<2>(table, 20, count)?;
                Self::Array { first: u32_at(table, 12)?, at: 20, count }
            }
            format @ (12 | 13) => {
                let count = u32_at(table, 12)? as usize;
                records::<12>(table, 16, count)?;
                Self::Groups { count, run: format == 12 }
            }
            _ => return None,
        };
        Some(format)
    }

    fn glyph(self, table: &[u8], ch: u32) -> Option<u16> {
        match self {
            Self::Bytes => {
                let [glyph] = records::<1>(table, 6, 256)?.get(ch as usize)?;
                Some(u16::from(*glyph))
            }
            Self::Segments { count } => Segments::of(table, count)?.glyph(table, u16::try_from(ch).ok()?),
            Self::Array { first, at, count } => {
                let index = ch.checked_sub(first)? as usize;
                records::<2>(table, at, count)?.get(index).map(be16)
            }
            Self::Groups { count, run } => {
                let groups = records::<12>(table, 16, count)?;
                let end = |group: &[u8; 12]| u32_at(group, 4).unwrap_or(u32::MAX);
                let mut group = Reader::new(groups.get(groups.partition_point(|group| end(group) < ch))?);
                let (start, _, glyph) = (group.u32()?, group.u32()?, group.u32()?);
                let into = ch.checked_sub(start)?;
                u16::try_from(if run { glyph.checked_add(into)? } else { glyph }).ok()
            }
        }
    }
}

/// The parallel arrays of format 4.
struct Segments<'a> {
    ends: &'a [[u8; 2]],
    starts: &'a [[u8; 2]],
    deltas: &'a [[u8; 2]],
    /// Position of the array of range offsets.
    offsets_at: usize,
}

impl<'a> Segments<'a> {
    fn of(table: &'a [u8], count: usize) -> Option<Self> {
        let mut reader = Reader::at(table, 14)?;
        let ends = reader.records(count)?;
        reader.skip(2)?;
        let (starts, deltas) = (reader.records(count)?, reader.records(count)?);
        let offsets_at = table.len().checked_sub(reader.rest().len())?;
        reader.records::<2>(count)?;
        Some(Self { ends, starts, deltas, offsets_at })
    }

    fn glyph(&self, table: &[u8], ch: u16) -> Option<u16> {
        let index = self.ends.partition_point(|end| be16(end) < ch);
        let into = ch.checked_sub(be16(self.starts.get(index)?))?;
        let delta = be16(self.deltas.get(index)?);
        // An offset is counted from its own position in the file.
        let at = self.offsets_at.saturating_add(index.saturating_mul(2));
        match u16_at(table, at)? {
            0 => Some(ch.wrapping_add(delta)),
            0xFFFF => None,
            offset => {
                let at = at.saturating_add(usize::from(offset)).saturating_add(usize::from(into).saturating_mul(2));
                match i16_at(table, at)? {
                    0 => None,
                    glyph => Some((glyph as u16).wrapping_add(delta)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_be_bytes()).collect()
    }

    /// A table with one subtable per `(platform, encoding, bytes)`.
    fn cmap(subtables: &[(u16, u16, Vec<u8>)]) -> (Vec<u8>, Cmap) {
        let mut data = words(&[0, subtables.len() as u16]);
        let mut offset = 4 + 8 * subtables.len();
        for (platform, encoding, bytes) in subtables {
            data.extend(words(&[*platform, *encoding, 0, offset as u16]));
            offset += bytes.len();
        }
        subtables.iter().for_each(|(_, _, bytes)| data.extend(bytes));
        let cmap = Cmap::read(&data, Span { start: 0, end: data.len() }).unwrap();
        (data, cmap)
    }

    /// 'a'..='c' by delta, 'x'..='y' through an array, and the end mark.
    fn segments() -> Vec<u8> {
        let (delta, from_first) = (5u16.wrapping_sub(97), 4);
        words(&[
            4, 0, 0, 6, 0, 0, 0, // Header, three segments.
            99, 121, 0xFFFF, 0, 97, 120, 0xFFFF, delta, 1, 1, // Ends, starts, deltas.
            0, from_first, 0, 40, 0, // Range offsets, then glyphs.
        ])
    }

    fn groups(format: u16) -> Vec<u8> {
        words(&[format, 0, 0, 0, 0, 0, 0, 2, 0, 65, 0, 70, 0, 9, 1, 0xF600, 1, 0xF602, 0, 100])
    }

    #[test]
    fn segments_groups_and_arrays_map_characters() {
        let (data, map) = cmap(&[(0, 3, segments()), (3, 10, groups(12))]);
        let get = |ch| map.glyph(&data, ch).map(|glyph| glyph.0);
        assert_eq!([get('a'), get('c'), get('d')], [Some(5), Some(7), None]);
        assert_eq!([get('x'), get('y'), get('z')], [Some(41), None, None], "0 in the array is no glyph");
        assert_eq!([get('A'), get('C')], [Some(9), Some(11)], "found in the second subtable");
        assert_eq!([get('\u{1F601}'), get('\u{1F603}')], [Some(101), None]);

        let (data, map) = cmap(&[(0, 6, groups(13))]);
        assert_eq!(map.glyph(&data, 'F'), Some(GlyphId(9)));
        let (data, map) = cmap(&[(3, 1, words(&[6, 0, 0, 65, 2, 7, 8]))]);
        assert_eq!(["A", "B", "C"].map(|c| map.glyph(&data, c.chars().next().unwrap())), [Some(GlyphId(7)), Some(GlyphId(8)), None]);
        let (data, map) = cmap(&[(0, 4, words(&[10, 0, 0, 0, 0, 0, 1, 0xF600, 0, 1, 77]))]);
        assert_eq!(map.glyph(&data, '\u{1F600}'), Some(GlyphId(77)));
        let mut bytes = words(&[0, 262, 0]);
        bytes.extend((0..=255).map(|n: u8| n.wrapping_add(1)));
        let (data, map) = cmap(&[(0, 0, bytes)]);
        assert_eq!([map.glyph(&data, 'A'), map.glyph(&data, 'ÿ')], [Some(GlyphId(66)), None]);
    }

    #[test]
    fn other_encodings_and_formats_are_passed_over() {
        let (data, map) = cmap(&[(1, 0, segments()), (3, 0, segments()), (3, 10, segments()), (0, 5, words(&[14, 0]))]);
        assert!(map.subtables.is_empty());
        assert_eq!(map.glyph(&data, 'a'), None);
    }
}
