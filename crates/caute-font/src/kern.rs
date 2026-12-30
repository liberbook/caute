//! `kern`: kerning as older fonts store it.

use crate::read::{be16, i16_at, records, u16_at, u32_at, Reader, Span};
use crate::GlyphId;

/// The horizontal subtables of a font.
#[derive(Debug, Clone, Default)]
pub(crate) struct Kern {
    subtables: Vec<Subtable>,
}

#[derive(Debug, Clone, Copy)]
struct Subtable {
    /// The whole subtable: format 2 counts its offsets from the header.
    table: Span,
    /// Size of that header.
    header: usize,
    format: u8,
}

impl Kern {
    pub fn read(data: &[u8], kern: Span) -> Option<Self> {
        let table = kern.of(data);
        // Microsoft's version is 16-bit 0; Apple's is 32-bit 1.0.
        let (apple, count, mut at) = match u16_at(table, 0)? {
            0 => (false, usize::from(u16_at(table, 2)?), 4usize),
            _ => (true, u32_at(table, 4)? as usize, 8),
        };
        let mut subtables = Vec::new();
        for _ in 0..count {
            let Some((subtable, wanted)) = Self::subtable(table, at, apple, count == 1) else { break };
            at = subtable.table.end;
            if wanted && matches!(subtable.format, 0 | 2 | 3) {
                let place = |at: usize| kern.start.saturating_add(at);
                let table = Span { start: place(subtable.table.start), end: place(subtable.table.end) };
                subtables.push(Subtable { table, ..subtable });
            }
        }
        Some(Self { subtables })
    }

    /// The subtable at `at`, and whether it kerns horizontal text.
    fn subtable(table: &[u8], at: usize, apple: bool, only: bool) -> Option<(Subtable, bool)> {
        let mut reader = Reader::at(table, at)?;
        let (header, length, format, wanted) = if apple {
            let (length, coverage, format) = (reader.offset32()?, reader.u8()?, reader.u8()?);
            // Neither vertical nor for variations.
            (8, length, format, coverage & 0xA0 == 0)
        } else {
            let (_, length, format, coverage) = (reader.u16()?, reader.u16()?, reader.u8()?, reader.u8()?);
            // The length has 16 bits, which large tables overflow; a lone
            // subtable goes to the end in any case.
            let length = if only { table.len().checked_sub(at)? } else { usize::from(length) };
            (6, length, format, coverage & 1 != 0)
        };
        let length = Some(length).filter(|length| *length >= header)?;
        Some((Subtable { table: Span::within(table, at, length)?, header, format }, wanted))
    }

    /// The value of the first subtable that has the pair.
    pub fn get(&self, data: &[u8], left: GlyphId, right: GlyphId) -> Option<i16> {
        self.subtables.iter().find_map(|subtable| {
            let table = subtable.table.of(data);
            let get = match subtable.format {
                0 => pair,
                2 => by_class,
                _ => by_small_class,
            };
            get(table, subtable.header, left.0, right.0)
        })
    }
}

/// Format 0: a sorted list of pairs.
fn pair(table: &[u8], header: usize, left: u16, right: u16) -> Option<i16> {
    let count = usize::from(u16_at(table, header)?);
    let pairs = records::<6>(table, header.checked_add(8)?, count)?;
    let wanted = [left.to_be_bytes(), right.to_be_bytes()];
    // Big-endian numbers sort as their bytes do.
    let found = pairs.binary_search_by(|record| record.iter().take(4).cmp(wanted.iter().flatten())).ok()?;
    i16_at(pairs.get(found)?, 4)
}

/// Format 2: a table of values by class. The classes are stored multiplied,
/// so that the sum of two is the position of their value.
fn by_class(table: &[u8], header: usize, left: u16, right: u16) -> Option<i16> {
    let mut reader = Reader::at(table, header)?;
    reader.skip(2)?;
    let (lefts, rights, values) = (reader.u16()?, reader.u16()?, reader.u16()?);
    let class = |classes: u16, glyph: u16| {
        let mut reader = Reader::at(table, usize::from(classes))?;
        let (first, count) = (reader.u16()?, reader.u16()?);
        let index = glyph.checked_sub(first)?;
        reader.records::<2>(usize::from(count))?.get(usize::from(index)).map(be16)
    };
    let row = class(lefts, left).filter(|row| *row >= values)?;
    let column = class(rights, right).unwrap_or(0);
    i16_at(table, usize::from(row).checked_add(usize::from(column))?)
}

/// Format 3: at most 256 classes and values.
fn by_small_class(table: &[u8], header: usize, left: u16, right: u16) -> Option<i16> {
    let mut reader = Reader::at(table, header)?;
    let glyphs = usize::from(reader.u16()?);
    let (values, rows, columns) = (reader.u8()?, usize::from(reader.u8()?), usize::from(reader.u8()?));
    reader.skip(1)?;
    let values = reader.records::<2>(usize::from(values))?;
    let (lefts, rights) = (reader.take(glyphs)?, reader.take(glyphs)?);
    let row = usize::from(*lefts.get(usize::from(left))?);
    let column = usize::from(*rights.get(usize::from(right))?);
    if row >= rows || column >= columns {
        return None;
    }
    let index = reader.rest().get(row.checked_mul(columns)?.checked_add(column)?)?;
    values.get(usize::from(*index)).map(|value| i16::from_be_bytes(*value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|value| (*value as u16).to_be_bytes()).collect()
    }

    fn get(data: &[u8], left: u16, right: u16) -> Option<i16> {
        let kern = Kern::read(data, Span { start: 0, end: data.len() })?;
        kern.get(data, GlyphId(left), GlyphId(right))
    }

    const PAIRS: [i32; 10] = [2, 0, 0, 0, 5, 6, -70, 5, 300, 20];

    #[test]
    fn pairs_in_the_first_horizontal_subtable_count() {
        let data = words(&[&[0, 1, 0, 26, 1][..], &PAIRS].concat());
        assert_eq!([get(&data, 5, 6), get(&data, 5, 300), get(&data, 6, 5)], [Some(-70), Some(20), None]);
        let vertical = words(&[&[0, 2, 0, 26, 0][..], &PAIRS, &[0, 20, 1, 1, 0, 0, 0, 5, 6, -1]].concat());
        assert_eq!([get(&vertical, 5, 6), get(&vertical, 5, 300)], [Some(-1), None]);
        let apple = words(&[&[1, 0, 0, 1, 0, 28, 0, 0][..], &PAIRS].concat());
        assert_eq!(get(&apple, 5, 6), Some(-70));
        for len in 0..data.len() {
            assert_eq!(get(&data[..len], 5, 6), None, "cut to {len}");
        }
    }

    #[test]
    fn classes_choose_a_value() {
        // Rows of 4 bytes from 14; left glyphs 5, 6 in rows 0, 1; right glyph 8 in column 1.
        let data = words(&[0, 1, 0, 40, 0x0201, 4, 22, 30, 14, 0, -1, 0, -2, 5, 2, 14, 18, 8, 1, 2]);
        assert_eq!([get(&data, 5, 8), get(&data, 6, 8), get(&data, 6, 9)], [Some(-1), Some(-2), Some(0)]);
        assert_eq!(get(&data, 7, 8), None);

        let mut small = words(&[1, 0, 0, 1, 0, 24, 3, 0, 2]);
        small.extend([2, 1, 2, 0, 0, 0, 0xFF, 0xF6, 0, 0, 0, 1, 0, 1]);
        assert_eq!([get(&small, 0, 1), get(&small, 1, 0)], [Some(-10), Some(0)]);
    }
}
