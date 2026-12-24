//! `GSUB`: ligatures. This is how an emoji font says that two regional
//! indicators are a flag and that people joined by zero-width joiners are a
//! family.

use crate::layout::{Coverage, Lookups};
use crate::limits::{LIGATURES, LIGATURE_GLYPHS};
use crate::read::{be16, follow16, records, u16_at, Reader};
use crate::GlyphId;

const LIGATURE: u16 = 4;
const EXTENSION: u16 = 7;

/// A run of glyphs that is drawn as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ligature {
    pub first: GlyphId,
    /// The glyphs that follow the first one.
    pub rest: Box<[GlyphId]>,
    /// The glyph drawn for all of them.
    pub glyph: GlyphId,
}

/// Every ligature of the font, in its order.
pub(crate) fn ligatures(gsub: &[u8]) -> Vec<Ligature> {
    let mut found = Vec::new();
    let Some(lookups) = Lookups::read(gsub, EXTENSION) else { return found };
    // Lookups and sets can share their bytes, so that a small table names
    // very many. What is looked at is bounded, whether it reads right or not.
    let mut left = LIGATURES;
    for subtable in (0..lookups.count()).flat_map(|index| lookups.subtables(index, LIGATURE)) {
        for (first, set) in sets(subtable).into_iter().flatten() {
            if read_set(first, set, &mut left, &mut found).is_none() {
                return found;
            }
        }
    }
    found
}

/// The first glyphs of a subtable, each with its set of ligatures.
fn sets(subtable: &[u8]) -> Option<impl Iterator<Item = (GlyphId, &[u8])>> {
    let coverage = Coverage::read(follow16(subtable, 2)?).filter(|_| u16_at(subtable, 0) == Some(1))?;
    let offsets = records::<2>(subtable, 6, usize::from(u16_at(subtable, 4)?))?;
    let set = |offset: &[u8; 2]| subtable.get(usize::from(be16(offset))..).unwrap_or(&[]);
    Some(coverage.glyphs().map(GlyphId).zip(offsets.iter().map(set)))
}

/// `None` when no more may be looked at: a set and each of its entries
/// take one from `left`.
fn read_set(first: GlyphId, set: &[u8], left: &mut usize, found: &mut Vec<Ligature>) -> Option<()> {
    *left = left.checked_sub(1)?;
    let count = u16_at(set, 0).map_or(0, usize::from);
    for offset in records::<2>(set, 2, count).unwrap_or(&[]) {
        *left = left.checked_sub(1)?;
        let read = || {
            let mut reader = Reader::at(set, usize::from(be16(offset)))?;
            let glyph = GlyphId(reader.u16()?);
            // The count includes the first glyph.
            let more = usize::from(reader.u16()?).checked_sub(1).filter(|more| *more < LIGATURE_GLYPHS)?;
            let rest = reader.records::<2>(more)?.iter().map(|glyph| GlyphId(be16(glyph))).collect();
            Some(Ligature { first, rest, glyph })
        };
        found.extend(read());
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_be_bytes()).collect()
    }

    /// Glyph 5 with two ligatures: 5 6 7 is 20, 5 6 is 21.
    fn subtable() -> Vec<u16> {
        vec![
            1, 8, 1, 14, // Format, coverage, one set.
            1, 1, 5, // Coverage.
            2, 6, 14, // The set: two ligatures.
            20, 3, 6, 7, // The first...
            21, 2, 6, // ...and the second.
        ]
    }

    fn check(found: &[Ligature]) {
        let rest = |glyphs: &[u16]| glyphs.iter().copied().map(GlyphId).collect();
        assert_eq!(
            found,
            [
                Ligature { first: GlyphId(5), rest: rest(&[6, 7]), glyph: GlyphId(20) },
                Ligature { first: GlyphId(5), rest: rest(&[6]), glyph: GlyphId(21) },
            ]
        );
    }

    #[test]
    fn ligatures_are_read_directly_and_through_an_extension() {
        let header = [1, 0, 0, 0, 10];
        let direct = [&header[..], &[1, 4], &[LIGATURE, 0, 1, 8], &subtable()].concat();
        check(&ligatures(&words(&direct)));
        let extended = [&header[..], &[1, 4], &[EXTENSION, 0, 1, 8], &[1, LIGATURE, 0, 8], &subtable()].concat();
        check(&ligatures(&words(&extended)));
        let other = [&header[..], &[1, 4], &[1, 0, 1, 8], &subtable()].concat();
        assert!(ligatures(&words(&other)).is_empty(), "single substitutions");
        let whole = words(&direct);
        for len in 0..whole.len() {
            assert!(ligatures(&whole[..len]).len() < 2, "cut to {len}");
        }
    }
}
