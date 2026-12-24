//! `CFF ` and `CFF2`: PostScript outlines. This file finds the parts of the
//! table; `dict` reads its settings and `program` runs the glyphs.

mod dict;
mod program;

use crate::outline::OutlineSink;
use crate::read::{be16, records, u16_at, u32_at, Reader, Span};
use crate::GlyphId;
use dict::{op, Dict};

/// The parts of the table needed to draw glyphs. Positions are counted from
/// the start of the table.
#[derive(Debug, Clone)]
pub(crate) struct Cff {
    table: Span,
    glyphs: Index,
    global_subrs: Index,
    /// One, or several in a font put together from parts (CJK).
    parts: Vec<Part>,
    /// Which part a glyph belongs to; `None` if there is only one.
    select: Option<usize>,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `CFF `, with the position of the glyph names (see `accent_glyph`).
    One { charset: usize },
    /// `CFF2`, with the position of the variation store.
    Two { store: Option<usize> },
}

/// Settings of a group of glyphs.
#[derive(Debug, Clone, Copy, Default)]
struct Part {
    subrs: Index,
    /// Which list of variation regions its glyphs start with.
    variation: u16,
}

impl Cff {
    pub fn read(data: &[u8], table: Span) -> Option<Self> {
        let bytes = table.of(data);
        let mut header = Reader::new(bytes);
        let (major, _, header_size) = (header.u8()?, header.u8()?, header.u8()?);
        match major {
            1 => Self::read_one(table, bytes, usize::from(header_size)),
            2 => Self::read_two(table, bytes, usize::from(header_size), usize::from(header.u16()?)),
            _ => None,
        }
    }

    fn read_one(table: Span, bytes: &[u8], header_size: usize) -> Option<Self> {
        let (_, names_end) = Index::read(bytes, header_size, false)?;
        let (settings, settings_end) = Index::read(bytes, names_end, false)?;
        let (_, strings_end) = Index::read(bytes, settings_end, false)?;
        let (global_subrs, _) = Index::read(bytes, strings_end, false)?;

        let top = Dict::new(settings.get(bytes, 0)?);
        let (glyphs, _) = Index::read(bytes, top.offset(op::GLYPHS)?, false)?;
        let (parts, select) = if top.has(op::COMPOSED) {
            (parts(bytes, top.offset(op::PARTS)?, false)?, Some(top.offset(op::PART_SELECT)?))
        } else {
            (vec![Part::read(bytes, &top, false)], None)
        };
        let kind = Kind::One { charset: top.offset(op::CHARSET).unwrap_or(0) };
        Some(Self { table, glyphs, global_subrs, parts, select, kind })
    }

    fn read_two(table: Span, bytes: &[u8], header_size: usize, top_size: usize) -> Option<Self> {
        let top_end = header_size.checked_add(top_size)?;
        let top = Dict::new(bytes.get(header_size..top_end)?);
        let (global_subrs, _) = Index::read(bytes, top_end, true)?;
        let (glyphs, _) = Index::read(bytes, top.offset(op::GLYPHS)?, true)?;
        let parts = parts(bytes, top.offset(op::PARTS)?, true)?;
        let kind = Kind::Two { store: top.offset(op::VARIATIONS) };
        Some(Self { table, glyphs, global_subrs, parts, select: top.offset(op::PART_SELECT), kind })
    }

    /// Hand the outline of a glyph to `sink`. `None` if there is no such
    /// glyph or it is damaged; the sink may then have received a part of it.
    pub fn outline<S: OutlineSink>(&self, data: &[u8], glyph: GlyphId, sink: &mut S) -> Option<()> {
        let table = self.table.of(data);
        let part = match self.select {
            Some(at) => self.parts.get(selected_part(table, at, glyph)?)?,
            None => self.parts.first()?,
        };
        program::run(self, table, part, glyph, sink)
    }

    /// The glyph for a character of Adobe's standard encoding, by which old
    /// fonts name the parts of an accented letter.
    fn accent_glyph(&self, table: &[u8], code: u8) -> Option<GlyphId> {
        let Kind::One { charset } = self.kind else { return None };
        let name = standard_name(code)?;
        match charset {
            // The predefined "ISOAdobe" order: glyphs by number of name.
            0 => Some(GlyphId(name)),
            // The "Expert" ones have no letters.
            1 | 2 => None,
            _ => named_glyph(table, charset, name),
        }
    }

    /// How many variation regions a list has: so many differences follow
    /// each value of a `blend`.
    fn regions(&self, table: &[u8], variation: u16) -> Option<usize> {
        let Kind::Two { store: Some(store) } = self.kind else { return None };
        // The store is preceded by its length.
        let store = table.get(store.checked_add(2)?..)?;
        let count = usize::from(u16_at(store, 6)?);
        let offset = records::<4>(store, 8, count)?.get(usize::from(variation))?;
        let list = store.get(u32::from_be_bytes(*offset) as usize..)?;
        u16_at(list, 4).map(usize::from)
    }
}

/// The settings of every part of a font.
fn parts(table: &[u8], at: usize, wide: bool) -> Option<Vec<Part>> {
    let (dicts, _) = Index::read(table, at, wide)?;
    // Parts are selected by a 16-bit number at most, usually a byte.
    let count = u32::from(u16::try_from(dicts.count).ok()?);
    Some((0..count).map(|index| dicts.get(table, index).map_or(Part::default(), |dict| Part::read(table, &Dict::new(dict), wide))).collect())
}

impl Part {
    /// From a dictionary that points to a private one. A part without
    /// subroutines is normal, and one whose settings are damaged is treated
    /// the same: glyphs that need them will have no outline.
    fn read(table: &[u8], dict: &Dict<'_>, wide: bool) -> Self {
        let read = || {
            let (size, start) = dict.pair(op::PRIVATE)?;
            let private = Dict::new(table.get(start..start.checked_add(size)?)?);
            let subrs = private
                .offset(op::SUBRS)
                .and_then(|offset| Index::read(table, start.checked_add(offset)?, wide))
                .map(|(index, _)| index)
                .unwrap_or_default();
            let variation = private.offset(op::VARIATION).and_then(|index| u16::try_from(index).ok()).unwrap_or(0);
            Some(Self { subrs, variation })
        };
        read().unwrap_or_default()
    }
}

/// A list of byte strings of different length.
#[derive(Debug, Clone, Copy, Default)]
struct Index {
    count: u32,
    /// Bytes per offset, 1 to 4.
    offset_size: usize,
    offsets: usize,
    /// Offsets are counted from the byte before the data.
    base: usize,
}

impl Index {
    /// The index at `at` and the position after it. `wide`: the count has 32
    /// bits (`CFF2`).
    fn read(table: &[u8], at: usize, wide: bool) -> Option<(Self, usize)> {
        let (count, header) = if wide { (u32_at(table, at)?, 4) } else { (u32::from(u16_at(table, at)?), 2) };
        let after_count = at.checked_add(header)?;
        if count == 0 {
            return Some((Self::default(), after_count));
        }
        let offset_size = usize::from(*table.get(after_count)?);
        if !(1..=4).contains(&offset_size) {
            return None;
        }
        let offsets = after_count.checked_add(1)?;
        let size = (count as usize).checked_add(1)?.checked_mul(offset_size)?;
        let base = offsets.checked_add(size)?.checked_sub(1)?;
        let index = Self { count, offset_size, offsets, base };
        let end = base.checked_add(index.offset(table, count)?)?;
        table.get(..end)?;
        Some((index, end))
    }

    #[inline]
    fn offset(&self, table: &[u8], index: u32) -> Option<usize> {
        let at = self.offsets.checked_add((index as usize).checked_mul(self.offset_size)?)?;
        let bytes = table.get(at..)?.get(..self.offset_size)?;
        Some(bytes.iter().fold(0, |value: usize, byte| (value << 8) | usize::from(*byte)))
    }

    #[inline]
    fn get<'a>(&self, table: &'a [u8], index: u32) -> Option<&'a [u8]> {
        if index >= self.count {
            return None;
        }
        let start = self.base.checked_add(self.offset(table, index)?)?;
        let end = self.base.checked_add(self.offset(table, index.checked_add(1)?)?)?;
        table.get(start..end)
    }
}

/// Which part of a composed font a glyph belongs to.
fn selected_part(table: &[u8], at: usize, glyph: GlyphId) -> Option<usize> {
    let mut reader = Reader::at(table, at)?;
    match reader.u8()? {
        0 => reader.rest().get(usize::from(glyph.0)).map(|part| usize::from(*part)),
        // Ranges by first glyph; the last one ends with the font.
        3 => {
            let count = usize::from(reader.u16()?);
            let ranges = reader.records::<3>(count)?;
            let after = ranges.partition_point(|range| u16_at(range, 0).is_some_and(|first| first <= glyph.0));
            let [_, _, part] = ranges.get(after.checked_sub(1)?)?;
            Some(usize::from(*part))
        }
        4 => {
            let count = reader.offset32()?;
            let ranges = reader.records::<6>(count)?;
            let after = ranges.partition_point(|range| u32_at(range, 0).is_some_and(|first| first <= u32::from(glyph.0)));
            u16_at(ranges.get(after.checked_sub(1)?)?, 4).map(usize::from)
        }
        _ => None,
    }
}

/// The glyph with a given name, by the font's own list of names. Glyph 0
/// ("missing") is not in it.
fn named_glyph(table: &[u8], at: usize, name: u16) -> Option<GlyphId> {
    let mut reader = Reader::at(table, at)?;
    let format = reader.u8()?;
    if format == 0 {
        let names = reader.rest().as_chunks::<2>().0;
        let index = names.iter().take(usize::from(u16::MAX)).position(|candidate| be16(candidate) == name)?;
        return u16::try_from(index.checked_add(1)?).ok().map(GlyphId);
    }
    let mut glyph = 1u16;
    loop {
        let first = reader.u16()?;
        let more = match format {
            1 => u16::from(reader.u8()?),
            2 => reader.u16()?,
            _ => return None,
        };
        if let Some(into) = name.checked_sub(first).filter(|into| *into <= more) {
            return glyph.checked_add(into).map(GlyphId);
        }
        glyph = glyph.checked_add(more)?.checked_add(1)?;
    }
}

/// Number of the name of a character in Adobe's standard encoding: runs of
/// `(first code, last code, first name)`.
fn standard_name(code: u8) -> Option<u16> {
    const RUNS: [(u8, u8, u16); 14] = [
        (32, 126, 1),
        (161, 175, 96),
        (177, 180, 111),
        (182, 189, 115),
        (191, 191, 123),
        (193, 200, 124),
        (202, 203, 132),
        (205, 208, 134),
        (225, 225, 138),
        (227, 227, 139),
        (232, 235, 140),
        (241, 241, 144),
        (245, 245, 145),
        (248, 251, 146),
    ];
    let (first, _, name) = RUNS.iter().find(|(first, last, _)| (*first..=*last).contains(&code))?;
    name.checked_add(u16::from(code.checked_sub(*first)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_is_a_list_of_strings() {
        let table = [9, 0, 2, 1, 1, 3, 4, b'a', b'b', b'c', 7];
        let (index, end) = Index::read(&table, 1, false).unwrap();
        assert_eq!((index.get(&table, 0), index.get(&table, 1), index.get(&table, 2)), (Some(&b"ab"[..]), Some(&b"c"[..]), None));
        assert_eq!(end, 10);
        assert!(Index::read(&table[..9], 1, false).is_none(), "data cut short");
        assert!(Index::read(&[0, 1, 5, 0, 0], 0, false).is_none(), "offsets of 5 bytes");
        assert_eq!(Index::read(&[0, 0, 9], 0, false).unwrap().1, 2, "an empty index is its count only");
    }

    #[test]
    fn parts_and_names_are_found_in_every_format() {
        let part = |table: &[u8], glyph| selected_part(table, 0, GlyphId(glyph));
        assert_eq!([part(&[0, 7, 8], 1), part(&[0, 7, 8], 2)], [Some(8), None]);
        let ranges = [3, 0, 2, 0, 0, 5, 0, 10, 6, 0, 20];
        assert_eq!([part(&ranges, 9), part(&ranges, 10)], [Some(5), Some(6)]);
        let wide = [4, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 9];
        assert_eq!(part(&wide, 3), Some(256));

        let named = |table: &[u8], name| named_glyph(table, 0, name).map(|glyph| glyph.0);
        assert_eq!([named(&[0, 0, 34, 0, 60], 60), named(&[0, 0, 34], 60)], [Some(2), None]);
        assert_eq!(named(&[1, 0, 34, 3, 0, 60, 1], 61), Some(6));
        assert_eq!(named(&[2, 0, 34, 0, 3], 36), Some(3));
        assert_eq!([standard_name(b'A'), standard_name(200), standard_name(251), standard_name(0)], [Some(34), Some(131), Some(149), None]);
    }
}
