//! Emoji pictures: `sbix` and `CBDT`/`CBLC`. Both hold the same picture in
//! one or several sizes ("strikes"), here always as PNG.

use crate::limits::PICTURE_SIDE;
use crate::read::{i16_at, records, u16_at, u32_at, Reader, Span};
use crate::GlyphId;

/// A picture of a glyph, not decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture<'a> {
    /// Offset of the left edge from the pen, in the picture's pixels.
    pub left: i16,
    /// Offset of the bottom edge from the baseline, upwards.
    pub bottom: i16,
    /// The font size the picture was drawn for; never 0.
    pub pixels_per_em: u16,
    pub png: &'a [u8],
}

/// Where the pictures of a font are.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Pictures {
    Sbix { table: Span, glyphs: u16 },
    Cbdt { locations: Span, pictures: Span },
}

impl Pictures {
    /// The picture of a glyph drawn for `pixels_per_em` or the next larger
    /// size, else the largest.
    pub fn get<'a>(&self, data: &'a [u8], glyph: GlyphId, pixels_per_em: u16) -> Option<Picture<'a>> {
        let picture = match self {
            Self::Sbix { table, glyphs } => sbix(table.of(data), *glyphs, glyph, pixels_per_em),
            Self::Cbdt { locations, pictures } => cbdt(locations.of(data), pictures.of(data), glyph, pixels_per_em),
        };
        picture.filter(|picture| picture.pixels_per_em > 0 && is_drawable(picture.png))
    }
}

/// Whether it is a PNG of a size that is decoded without a second thought.
fn is_drawable(png: &[u8]) -> bool {
    let side = |at| u32_at(png, at).is_some_and(|side| (1..=PICTURE_SIDE).contains(&side));
    png.starts_with(b"\x89PNG\r\n\x1a\n") && side(16) && side(20)
}

/// The strike to use: `(size, strike)` with the smallest size that is large
/// enough, else the largest; the first of equals.
fn best_strike<T>(strikes: impl Iterator<Item = (u16, T)>, wanted: u16) -> Option<(u16, T)> {
    strikes.reduce(|best, next| {
        let better = if best.0 >= wanted { next.0 >= wanted && next.0 < best.0 } else { next.0 > best.0 };
        if better { next } else { best }
    })
}

fn sbix(table: &[u8], glyphs: u16, glyph: GlyphId, wanted: u16) -> Option<Picture<'_>> {
    if glyph.0 >= glyphs {
        return None;
    }
    let strikes = records::<4>(table, 8, u32_at(table, 4)? as usize)?.iter().filter_map(|offset| {
        let strike = table.get(u32::from_be_bytes(*offset) as usize..)?;
        Some((u16_at(strike, 0)?, strike))
    });
    let (pixels_per_em, strike) = best_strike(strikes, wanted)?;
    let mut glyph = usize::from(glyph.0);
    // "dupe": the picture is that of another glyph. Once is all that makes
    // sense; a few more do no harm.
    for _ in 0..4 {
        let at = |index: usize| u32_at(strike, index.checked_mul(4)?.checked_add(4)?).map(|offset| offset as usize);
        let mut image = Reader::new(strike.get(at(glyph)?..at(glyph.checked_add(1)?)?)?);
        let (left, bottom, kind) = (image.i16()?, image.i16()?, image.take(4)?);
        match kind {
            b"png " => return Some(Picture { left, bottom, pixels_per_em, png: image.rest() }),
            b"dupe" => glyph = usize::from(image.u16().filter(|other| *other < glyphs)?),
            _ => return None,
        }
    }
    None
}

/// Where `CBLC` says a glyph's picture is.
struct Location {
    offset: usize,
    /// 17, 18 or 19: which metrics are in front of the PNG.
    format: u16,
    /// The metrics if all glyphs share them: height, width, left, top.
    shared: Option<[u8; 4]>,
}

fn cbdt<'a>(locations: &[u8], pictures: &'a [u8], glyph: GlyphId, wanted: u16) -> Option<Picture<'a>> {
    let strikes = records::<48>(locations, 8, u32_at(locations, 4)? as usize)?.iter().filter_map(|strike| {
        let (first, last) = (u16_at(strike, 40)?, u16_at(strike, 42)?);
        let [pixels_per_em] = strike.get(44..45)? else { return None };
        (first..=last).contains(&glyph.0).then_some((u16::from(*pixels_per_em), strike))
    });
    let (pixels_per_em, strike) = best_strike(strikes, wanted)?;
    let list = locations.get(u32_at(strike, 0)? as usize..)?;
    let ranges = records::<8>(list, 0, u32_at(strike, 8)? as usize)?;
    let range = ranges.iter().find(|range| {
        let bound = |at| u16_at(*range, at);
        bound(0).zip(bound(2)).is_some_and(|(first, last)| (first..=last).contains(&glyph.0))
    })?;
    let index = usize::from(glyph.0.checked_sub(u16_at(range, 0)?)?);
    let location = locate(list.get(u32_at(range, 4)? as usize..)?, glyph, index)?;

    let mut picture = Reader::at(pictures, location.offset)?;
    let own = |picture: &mut Reader<'_>, size| picture.take(size)?.first_chunk().copied();
    let [height, _, left, top] = match location.format {
        17 => own(&mut picture, 5)?,
        18 => own(&mut picture, 8)?,
        19 => location.shared?,
        _ => return None,
    };
    let size = picture.offset32()?;
    Some(Picture {
        left: i16::from(i8::from_be_bytes([left])),
        bottom: i16::from(i8::from_be_bytes([top])).saturating_sub(i16::from(height)),
        pixels_per_em,
        png: picture.take(size)?,
    })
}

/// Find glyph number `index` of a range.
fn locate(subtable: &[u8], glyph: GlyphId, index: usize) -> Option<Location> {
    let mut reader = Reader::new(subtable);
    let (kind, format, base) = (reader.u16()?, reader.u16()?, reader.offset32()?);
    let mut shared = None;
    let offset = match kind {
        1 => u32_at(reader.rest(), index.checked_mul(4)?)? as usize,
        3 => usize::from(u16_at(reader.rest(), index.checked_mul(2)?)?),
        // Pictures of one size and with the same metrics.
        2 => {
            let size = reader.offset32()?;
            shared = Some(*reader.rest().first_chunk()?);
            size.checked_mul(index)?
        }
        // The same or not, for some glyphs of the range only.
        4 => {
            let count = reader.offset32()?;
            let pairs = reader.records::<4>(count)?;
            let found = pairs.iter().find(|pair| u16_at(*pair, 0) == Some(glyph.0))?;
            usize::from(u16_at(found, 2)?)
        }
        5 => {
            let size = reader.offset32()?;
            shared = Some(*reader.take(8)?.first_chunk()?);
            let count = reader.offset32()?;
            let glyphs = reader.records::<2>(count)?;
            size.checked_mul(glyphs.binary_search(&glyph.0.to_be_bytes()).ok()?)?
        }
        _ => return None,
    };
    Some(Location { offset: base.checked_add(offset)?, format, shared })
}

/// Whether a table is worth looking into.
pub(crate) fn is_sbix(table: &[u8]) -> bool {
    i16_at(table, 0) == Some(1) && u32_at(table, 4).is_some_and(|strikes| strikes > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(side: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend([side.to_be_bytes(), side.to_be_bytes()].concat());
        png
    }

    fn longs(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_be_bytes()).collect()
    }

    #[test]
    fn the_next_larger_strike_is_chosen() {
        let best = |sizes: &[u16], wanted| best_strike(sizes.iter().map(|size| (*size, ())), wanted).map(|best| best.0);
        assert_eq!([best(&[20, 64, 32], 24), best(&[20, 64, 32], 99), best(&[64, 20], 20)], [Some(32), Some(64), Some(20)]);
        assert_eq!(best(&[], 1), None);
    }

    /// Two glyphs: a picture, and a reference to it.
    fn sbix_table(picture: &[u8]) -> Vec<u8> {
        let mut table = vec![0, 1, 0, 0];
        table.extend(longs(&[1, 12]));
        table.extend([0, 32, 0, 72]);
        let first = 16;
        let second = first + 8 + picture.len() as u32;
        table.extend(longs(&[first, second, second + 10]));
        table.extend([&[0, 2, 0xFF, 0xFD][..], b"png ", picture, &[0, 0, 0, 0], b"dupe", &[0, 0]].concat());
        table
    }

    #[test]
    fn sbix_pictures_and_references() {
        let table = sbix_table(&png(32));
        let pictures = Pictures::Sbix { table: Span { start: 0, end: table.len() }, glyphs: 2 };
        let expected = Picture { left: 2, bottom: -3, pixels_per_em: 32, png: &png(32) };
        assert!(is_sbix(&table));
        assert_eq!(pictures.get(&table, GlyphId(0), 16), Some(expected));
        assert_eq!(pictures.get(&table, GlyphId(1), 16), Some(expected));
        assert_eq!(pictures.get(&table, GlyphId(2), 16), None);
        let huge = sbix_table(&png(1 << 20));
        assert_eq!(pictures.get(&huge, GlyphId(0), 16), None, "a picture that would fill the memory");
    }

    /// Glyphs 4 and 5 with small metrics, found by `index` (without header).
    fn cbdt_table(kind: u16, format: u16, index: &[u8]) -> (Vec<u8>, Pictures) {
        let mut table = vec![0, 3, 0, 0];
        table.extend(longs(&[1, 56, 0, 1]));
        table.extend([0; 28]);
        table.extend([0, 4, 0, 5, 109, 109, 32, 1]);
        table.extend([0, 4, 0, 5, 0, 0, 0, 8]);
        table.extend([kind.to_be_bytes(), format.to_be_bytes()].concat());
        table.extend(longs(&[4]));
        table.extend(index);
        let locations = Span { start: 0, end: table.len() };
        table.extend([0, 3, 0, 0]);
        let picture = png(8);
        for left in [1, 2] {
            if format == 17 {
                table.extend([10, 10, left, 8, 0]);
            }
            table.extend(longs(&[picture.len() as u32]));
            table.extend(&picture);
        }
        let pictures = Span { start: locations.end, end: table.len() };
        (table, Pictures::Cbdt { locations, pictures })
    }

    #[test]
    fn cbdt_pictures_are_found_by_every_kind_of_index() {
        let size = 5 + 4 + 24;
        let pairs = [&longs(&[2])[..], &[0, 4, 0, 0, 0, 5, 0, size]].concat();
        for (kind, index) in [(1, longs(&[0, size.into()])), (3, vec![0, 0, 0, size]), (4, pairs)] {
            let (table, pictures) = cbdt_table(kind, 17, &index);
            let get = |glyph| pictures.get(&table, GlyphId(glyph), 16).map(|p| (p.left, p.bottom, p.pixels_per_em, p.png == png(8)));
            assert_eq!([get(4), get(5), get(6)], [Some((1, -2, 109, true)), Some((2, -2, 109, true)), None], "index format {kind}");
        }
        let shared = [10, 10, 7, 9, 0, 0, 0, 0];
        let all = [&longs(&[28])[..], &shared].concat();
        let some = [&all[..], &longs(&[2]), &[0, 4, 0, 5]].concat();
        for (kind, index) in [(2, all), (5, some)] {
            let (table, pictures) = cbdt_table(kind, 19, &index);
            let picture = pictures.get(&table, GlyphId(5), 16).unwrap();
            assert_eq!((picture.left, picture.bottom), (7, -1), "index format {kind}");
        }
    }
}
