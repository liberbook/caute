//! Sizes: `head`, `maxp`, `hhea`, `hmtx` and `OS/2`.

use crate::read::{be16, i16_at, records, u16_at, u32_at, Span};
use crate::GlyphId;

/// What `head` says that is used here.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Head {
    pub units_per_em: u16,
    /// Whether `loca` holds 32-bit offsets.
    pub long_offsets: bool,
}

impl Head {
    pub fn read(head: &[u8]) -> Option<Self> {
        head.get(..54)?;
        let units_per_em = u16_at(head, 18).filter(|units| (16..=16384).contains(units))?;
        let long_offsets = match u16_at(head, 50)? {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(Self { units_per_em, long_offsets })
    }
}

/// Number of glyphs, from `maxp`.
pub(crate) fn glyph_count(maxp: &[u8]) -> Option<u16> {
    let known = matches!(u32_at(maxp, 0)?, 0x0000_5000 | 0x0001_0000);
    u16_at(maxp, 4).filter(|count| known && *count > 0)
}

/// Height of a line above and below the baseline, in font units; below is
/// negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LineMetrics {
    pub ascent: i16,
    pub descent: i16,
}

impl LineMetrics {
    /// `hhea`, unless the font asks for its typographic metrics
    /// (`USE_TYPO_METRICS`). Where `hhea` has 0, the typographic value and
    /// then the Windows one stand in.
    pub fn read(hhea: &[u8], os2: Option<&[u8]>) -> Option<Self> {
        let (ascent, descent) = (i16_at(hhea, 4)?, i16_at(hhea, 6)?);
        let Some(os2) = os2.and_then(Os2::read) else {
            return Some(Self { ascent, descent });
        };
        if os2.use_typographic {
            return Some(os2.typographic);
        }
        let first = |values: [i16; 3]| values.into_iter().find(|value| *value != 0).unwrap_or(0);
        Some(Self {
            ascent: first([ascent, os2.typographic.ascent, os2.windows.ascent]),
            descent: first([descent, os2.typographic.descent, os2.windows.descent]),
        })
    }
}

struct Os2 {
    use_typographic: bool,
    typographic: LineMetrics,
    windows: LineMetrics,
}

impl Os2 {
    fn read(os2: &[u8]) -> Option<Self> {
        let version = u16_at(os2, 0)?;
        // A table shorter than its version requires is not believed.
        os2.get(..[78, 86, 96, 96, 96, 100].get(usize::from(version)).copied()?)?;
        Some(Self {
            use_typographic: version >= 4 && u16_at(os2, 62)? & (1 << 7) != 0,
            typographic: LineMetrics { ascent: i16_at(os2, 68)?, descent: i16_at(os2, 70)? },
            // Stored as a distance, so its sign is turned.
            windows: LineMetrics { ascent: i16_at(os2, 74)?, descent: i16_at(os2, 76)?.wrapping_neg() },
        })
    }
}

/// `hmtx`: advances, the last of which holds for all further glyphs.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Advances {
    table: Span,
    count: usize,
    glyphs: u16,
}

impl Advances {
    pub fn read(data: &[u8], hhea: &[u8], hmtx: Option<Span>, glyphs: u16) -> Option<Self> {
        let table = hmtx?;
        let count = usize::from(u16_at(hhea, 34).filter(|count| *count > 0)?);
        records::<4>(table.of(data), 0, count)?;
        Some(Self { table, count, glyphs })
    }

    pub fn get(&self, data: &[u8], glyph: GlyphId) -> Option<u16> {
        let metrics = records::<4>(self.table.of(data), 0, self.count)?;
        let own = metrics.get(usize::from(glyph.0));
        let [advance, _] = own.or_else(|| metrics.last().filter(|_| glyph.0 < self.glyphs))?.as_chunks::<2>().0 else {
            return None;
        };
        Some(be16(advance))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os2(version: u16, selection: u16, values: [i16; 4]) -> Vec<u8> {
        let mut table = vec![0; 100];
        table[..2].copy_from_slice(&version.to_be_bytes());
        table[62..64].copy_from_slice(&selection.to_be_bytes());
        for (at, value) in [68, 70, 74, 76].into_iter().zip(values) {
            table[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        table
    }

    #[test]
    fn line_metrics_come_from_the_table_the_font_asks_for() {
        let hhea = |ascent: i16, descent: i16| {
            let mut table = vec![0; 36];
            table[4..6].copy_from_slice(&ascent.to_be_bytes());
            table[6..8].copy_from_slice(&descent.to_be_bytes());
            table
        };
        let read = |hhea: &[u8], os2: &[u8]| {
            let line = LineMetrics::read(hhea, Some(os2)).unwrap();
            (line.ascent, line.descent)
        };
        let values = [700, -200, 900, 300];
        assert_eq!(read(&hhea(800, -250), &os2(4, 0, values)), (800, -250));
        assert_eq!(read(&hhea(800, -250), &os2(4, 1 << 7, values)), (700, -200));
        assert_eq!(read(&hhea(800, -250), &os2(3, 1 << 7, values)), (800, -250), "the bit came with version 4");
        assert_eq!(read(&hhea(0, 0), &os2(4, 0, values)), (700, -200));
        assert_eq!(read(&hhea(0, 0), &os2(4, 0, [0, 0, 900, 300])), (900, -300));
        assert_eq!(read(&hhea(800, -250), &os2(4, 1 << 7, values)[..70]), (800, -250), "too short");
        assert_eq!(LineMetrics::read(&[0; 5], None), None);
    }

    #[test]
    fn the_last_advance_holds_for_the_rest() {
        let mut data = vec![0; 36];
        data[35] = 2; // Two metrics...
        let hmtx = [1, 0, 0, 0, 2, 0, 0, 0, 9, 9, 9, 9]; // ...then side bearings.
        data.extend(hmtx);
        let span = Span { start: 36, end: 48 };
        let advances = Advances::read(&data, &data[..36], Some(span), 4).unwrap();
        let get = |glyph| advances.get(&data, GlyphId(glyph));
        assert_eq!([get(0), get(1), get(3), get(4)], [Some(0x100), Some(0x200), Some(0x200), None]);
        assert!(Advances::read(&data[..40], &data[..36], Some(span), 4).is_none());
    }
}
