//! One face of a font, ready to use.

use crate::bitmap::{is_sbix, Picture, Pictures};
use crate::cff::Cff;
use crate::cmap::Cmap;
use crate::glyf::Glyphs;
use crate::gpos::PairPositioning;
use crate::gsub::{self, Ligature};
use crate::kern::Kern;
use crate::metrics::{glyph_count, Advances, Head, LineMetrics};
use crate::outline::OutlineSink;
use crate::read::Span;
use crate::sfnt::{Directory, FontError};
use crate::GlyphId;

/// A font face. `D` is whatever holds the file: a `Vec<u8>`, a `&[u8]`, a
/// `Cow`.
///
/// Opening it reads the directory and the headers of the tables; what they
/// describe is looked up in the file's bytes when it is asked for. Only
/// opening allocates.
pub struct Face<D> {
    data: D,
    units_per_em: u16,
    glyphs: u16,
    line: LineMetrics,
    advances: Advances,
    characters: Cmap,
    kerning: Kern,
    shapes: Shapes,
    pictures: Option<Pictures>,
    substitutions: Span,
    positions: Span,
}

#[derive(Debug)]
enum Shapes {
    None,
    TrueType(Glyphs),
    PostScript(Cff),
}

impl<D> std::fmt::Debug for Face<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face")
            .field("units_per_em", &self.units_per_em)
            .field("glyphs", &self.glyphs)
            .field("line", &self.line)
            .finish_non_exhaustive()
    }
}

impl<D: AsRef<[u8]>> Face<D> {
    /// Open face number `index` of a font file (0 unless it is a
    /// collection). An error means that nothing could be drawn with it; a
    /// damaged table that is not essential counts as absent.
    pub fn open(data: D, index: u32) -> Result<Self, FontError> {
        let bytes = data.as_ref();
        let directory = Directory::open(bytes, index)?;
        let table = |tag| directory.table(tag);
        let bytes_of = |tag| table(tag).map(|span| span.of(bytes));

        let head = bytes_of(b"head").and_then(Head::read).ok_or(FontError::Damaged("head"))?;
        let glyphs = bytes_of(b"maxp").and_then(glyph_count).ok_or(FontError::Damaged("maxp"))?;
        let hhea = bytes_of(b"hhea").filter(|hhea| hhea.len() >= 36).ok_or(FontError::Damaged("hhea"))?;
        let line = LineMetrics::read(hhea, bytes_of(b"OS/2")).ok_or(FontError::Damaged("hhea"))?;

        let shapes = match (table(b"glyf"), table(b"loca")) {
            (Some(glyf), Some(loca)) => Shapes::TrueType(Glyphs::new(glyf, loca, &head)),
            _ => [table(b"CFF "), table(b"CFF2")]
                .into_iter()
                .flatten()
                .find_map(|span| Cff::read(bytes, span))
                .map_or(Shapes::None, Shapes::PostScript),
        };
        let pictures = match (table(b"sbix"), table(b"CBLC"), table(b"CBDT")) {
            (Some(table), _, _) if is_sbix(table.of(bytes)) => Some(Pictures::Sbix { table, glyphs }),
            (_, Some(locations), Some(pictures)) => Some(Pictures::Cbdt { locations, pictures }),
            _ => None,
        };
        Ok(Self {
            units_per_em: head.units_per_em,
            glyphs,
            line,
            advances: Advances::read(bytes, hhea, table(b"hmtx"), glyphs).unwrap_or_default(),
            characters: table(b"cmap").and_then(|span| Cmap::read(bytes, span)).unwrap_or_default(),
            kerning: table(b"kern").and_then(|span| Kern::read(bytes, span)).unwrap_or_default(),
            shapes,
            pictures,
            substitutions: table(b"GSUB").unwrap_or_default(),
            positions: table(b"GPOS").unwrap_or_default(),
            data,
        })
    }

    /// Size of the em square; from 16 to 16384.
    pub fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    /// Number of glyphs; at least 1.
    pub fn glyph_count(&self) -> u16 {
        self.glyphs
    }

    /// Height of a line above the baseline, in font units.
    pub fn ascent(&self) -> i16 {
        self.line.ascent
    }

    /// Depth of a line below the baseline, in font units: a negative number.
    pub fn descent(&self) -> i16 {
        self.line.descent
    }

    /// The glyph for a character, `None` if the font has none.
    #[inline]
    pub fn glyph(&self, ch: char) -> Option<GlyphId> {
        self.characters.glyph(self.data.as_ref(), ch)
    }

    /// How far a glyph moves the pen, in font units; 0 if the font does not
    /// say.
    pub fn advance(&self, glyph: GlyphId) -> u16 {
        self.advances.get(self.data.as_ref(), glyph).unwrap_or(0)
    }

    /// What the `kern` table adds between two glyphs, in font units. See
    /// [`Face::pair_positioning`] for the newer table.
    pub fn kerning(&self, left: GlyphId, right: GlyphId) -> i16 {
        self.kerning.get(self.data.as_ref(), left, right).unwrap_or(0)
    }

    /// Kerning from the `GPOS` table, if the font has any there.
    pub fn pair_positioning(&self) -> Option<PairPositioning<'_>> {
        PairPositioning::read(self.positions.of(self.data.as_ref()))
    }

    /// Hand the outline of a glyph to `sink`; whether it has one. A damaged
    /// glyph counts as having none, but the sink may have received a part of
    /// it.
    pub fn outline<S: OutlineSink>(&self, glyph: GlyphId, sink: &mut S) -> bool {
        let data = self.data.as_ref();
        let done = match &self.shapes {
            Shapes::None => None,
            Shapes::TrueType(glyphs) => glyphs.outline(data, glyph, sink),
            Shapes::PostScript(cff) => cff.outline(data, glyph, sink),
        };
        done.is_some()
    }

    /// The colour picture of a glyph drawn for `pixels_per_em`, or for the
    /// next larger size there is, else for the largest.
    pub fn picture(&self, glyph: GlyphId, pixels_per_em: u16) -> Option<Picture<'_>> {
        self.pictures?.get(self.data.as_ref(), glyph, pixels_per_em)
    }

    /// Every ligature of the font, in its order.
    pub fn ligatures(&self) -> Vec<Ligature> {
        gsub::ligatures(self.substitutions.of(self.data.as_ref()))
    }
}
