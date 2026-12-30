//! `GPOS`: kerning as modern fonts store it, as pairs of glyphs or of glyph
//! classes.

use crate::layout::{class_of, feature_lookups, Coverage, Lookups};
use crate::read::{be16, follow16, i16_at, records, u16_at};
use crate::GlyphId;

const PAIR: u16 = 2;
const EXTENSION: u16 = 9;
/// In a value: the change of the advance. Values are 16-bit numbers in the
/// order of their bits.
const X_ADVANCE: u16 = 1 << 2;
const BEFORE_ADVANCE: u16 = 0b11;

/// The `kern` feature of a font.
#[derive(Debug, Clone)]
pub struct PairPositioning<'a> {
    /// The subtables of each lookup.
    lookups: Vec<Vec<&'a [u8]>>,
}

impl<'a> PairPositioning<'a> {
    pub(crate) fn read(gpos: &'a [u8]) -> Option<Self> {
        let all = Lookups::read(gpos, EXTENSION)?;
        let lookups: Vec<Vec<&[u8]>> = feature_lookups(gpos, b"kern")
            .into_iter()
            .map(|index| all.subtables(index, PAIR).collect())
            .filter(|subtables: &Vec<_>| !subtables.is_empty())
            .collect();
        (!lookups.is_empty()).then_some(Self { lookups })
    }

    /// What to add to the advance of `left` when `right` follows, in font
    /// units. In each lookup the first subtable that knows the pair counts.
    pub fn get(&self, left: GlyphId, right: GlyphId) -> i32 {
        self.lookups
            .iter()
            .filter_map(|subtables| subtables.iter().find_map(|subtable| adjustment(subtable, left.0, right.0)))
            .fold(0, |sum: i32, value| sum.saturating_add(i32::from(value)))
    }
}

/// `None` if the subtable does not know the pair: the next one is asked.
fn adjustment(subtable: &[u8], left: u16, right: u16) -> Option<i16> {
    let covered = Coverage::read(follow16(subtable, 2)?)?.index(left)?;
    let (first, second) = (u16_at(subtable, 4)?, u16_at(subtable, 6)?);
    let both_size = value_size(first).saturating_add(value_size(second));
    // Position of the advance in the value of the first glyph.
    let advance = |value: &[u8]| match first & X_ADVANCE {
        0 => Some(0),
        _ => i16_at(value, value_size(first & BEFORE_ADVANCE)),
    };
    match u16_at(subtable, 0)? {
        1 => {
            let count = usize::from(u16_at(subtable, 8)?);
            let set = subtable.get(usize::from(be16(records(subtable, 10, count)?.get(covered)?))..)?;
            // Records of the second glyph and the two values, by glyph.
            let size = both_size.saturating_add(2);
            let pairs = set.get(2..)?.get(..usize::from(u16_at(set, 0)?).checked_mul(size)?)?;
            advance(find(pairs, size, right)?.get(2..)?)
        }
        2 => {
            let (classes1, classes2) = (follow16(subtable, 8)?, follow16(subtable, 10)?);
            let (row, column) = (usize::from(class_of(classes1, left)), usize::from(class_of(classes2, right)));
            let (rows, columns) = (usize::from(u16_at(subtable, 12)?), usize::from(u16_at(subtable, 14)?));
            if row >= rows || column >= columns {
                return None;
            }
            let index = row.checked_mul(columns)?.checked_add(column)?;
            advance(subtable.get(index.checked_mul(both_size)?.checked_add(16)?..)?)
        }
        _ => None,
    }
}

fn value_size(format: u16) -> usize {
    (format.count_ones() as usize).saturating_mul(2)
}

/// The record of `size` bytes that starts with `glyph`, in a sorted list.
fn find(records: &[u8], size: usize, glyph: u16) -> Option<&[u8]> {
    let (mut low, mut high) = (0usize, records.len().checked_div(size)?);
    while low < high {
        let middle = low.midpoint(high);
        let record = records.get(middle.checked_mul(size)?..)?.get(..size)?;
        match u16_at(record, 0)?.cmp(&glyph) {
            std::cmp::Ordering::Equal => return Some(record),
            std::cmp::Ordering::Less => low = middle.checked_add(1)?,
            std::cmp::Ordering::Greater => high = middle,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|value| (*value as u16).to_be_bytes()).collect()
    }

    /// A table whose `kern` feature uses lookup 1 (of 2) with `subtables`.
    fn table(subtables: &[&[i32]]) -> Vec<u8> {
        let mut lookup = vec![2, 0, subtables.len() as i32];
        let mut offset = 6 + 2 * subtables.len() as i32;
        for subtable in subtables {
            lookup.push(offset);
            offset += 2 * subtable.len() as i32;
        }
        lookup.extend(subtables.concat());
        let kern = i32::from(u16::from_be_bytes(*b"ke"));
        let kern2 = i32::from(u16::from_be_bytes(*b"rn"));
        // Header; the features at 10; the lookups at 26.
        let mut out = vec![1, 0, 0, 10, 24, 1, kern, kern2, 8, 0, 1, 1];
        out.extend([2, 6, 6]);
        out.extend(lookup);
        words(&out)
    }

    #[test]
    fn pairs_by_glyph_and_by_class() {
        // By glyph: 5 with 8 and 9; the values hold a placement and the advance.
        let by_glyph = [1, 12, 0b101, 0, 1, 18, 1, 1, 5, 2, 8, 99, -30, 9, 99, -40];
        // By class: glyphs 5 and 6 are covered; 6 is in class 1; 8 is in class 1.
        let by_class = [2, 24, 0b100, 0, 32, 40, 2, 2, 0, -1, -2, -3, 1, 2, 5, 6, 1, 6, 1, 1, 1, 8, 1, 1];
        let data = table(&[&by_glyph, &by_class]);
        let pairs = PairPositioning::read(&data).unwrap();
        let get = |left, right| pairs.get(GlyphId(left), GlyphId(right));
        assert_eq!([get(5, 8), get(5, 9)], [-30, -40]);
        assert_eq!([get(5, 7), get(6, 7), get(6, 8)], [0, -2, -3], "left to the classes");
        assert_eq!(get(7, 8), 0);
        for len in 0..data.len() {
            if let Some(pairs) = PairPositioning::read(&data[..len]) {
                pairs.get(GlyphId(5), GlyphId(9));
                pairs.get(GlyphId(6), GlyphId(8));
            }
        }
    }
}
