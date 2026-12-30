//! Fonts: finding them, measuring text and rasterising glyphs.
//!
//! Two narrow traits, split by who needs what:
//!
//! * [`FontMetrics`] - sizes only. This is all text layout uses, so layout
//!   and widgets can be tested with [`FixedFonts`], which needs no font files.
//! * [`GlyphSource`] - pixels. Used only when painting.
//!
//! [`FontSet`] implements both on top of `caute-font`, with per-character and
//! per-glyph caches, automatic fallback to other installed fonts for
//! characters the chosen font lacks, and colour emoji from a bitmap emoji
//! font. *Where* font files live is hidden behind [`FontLocator`];
//! [`Fontconfig`] is the standard Linux implementation and
//! [`CachedLocator`] wraps any locator with an on-disk cache.

mod cache;
mod fixed;
mod hash;
mod ligatures;
mod locate;
mod set;

use std::rc::Rc;

pub use cache::CachedLocator;
pub use fixed::FixedFonts;
pub use locate::{
    system_font_cache, Chain, EmbeddedFont, FontFile, FontLocator, FontQuery, FontSource, Fontconfig,
};
pub use set::{FontNames, FontSet};

use crate::image::Bitmap;

/// Generic family of a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    /// The interface and message text.
    Sans,
    /// Code snippets.
    Mono,
}

/// Identifies one face of the font configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontKey {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
}

impl FontKey {
    pub const SANS: FontKey = FontKey::regular(Family::Sans);
    pub const SANS_BOLD: FontKey = FontKey { family: Family::Sans, bold: true, italic: false };
    pub const MONO: FontKey = FontKey::regular(Family::Mono);

    pub const fn regular(family: Family) -> Self {
        Self { family, bold: false, italic: false }
    }
}

/// Vertical metrics of a face at some size, in pixels. All values positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VMetrics {
    /// Distance from the baseline up to the top of tall glyphs.
    pub ascent: f32,
    /// Distance from the baseline down to the bottom of hanging glyphs.
    pub descent: f32,
}

/// Text measurement. `px` is always the font size in pixels per em.
pub trait FontMetrics {
    fn v_metrics(&self, font: FontKey, px: f32) -> VMetrics;

    /// Horizontal advance of one character.
    fn advance(&self, font: FontKey, px: f32, ch: char) -> f32;

    /// Kerning adjustment between two adjacent characters (usually <= 0).
    fn kerning(&self, font: FontKey, px: f32, left: char, right: char) -> f32;

    /// Advance of an emoji cluster (one emoji as the reader sees it: a
    /// face, a flag, a family joined by zero-width joiners, a hand with
    /// a skin tone) drawn in colour at text size `px`, or `None` if
    /// there are no colour glyphs for it (the cluster is then measured
    /// and drawn as ordinary text).
    fn emoji_advance(&self, px: f32, cluster: &str) -> Option<f32>;

    /// Width of a string laid out on one line, without emoji handling.
    fn text_width(&self, font: FontKey, px: f32, text: &str) -> f32 {
        let mut width = 0.0;
        let mut previous = None;
        for ch in text.chars() {
            if let Some(left) = previous {
                width += self.kerning(font, px, left, ch);
            }
            width += self.advance(font, px, ch);
            previous = Some(ch);
        }
        width
    }
}

/// Number of horizontal sub-pixel positions glyphs are rasterised at.
/// More steps give more even letter spacing at the cost of cache size.
pub const SUBPIXEL_STEPS: u8 = 4;

/// An 8-bit coverage mask of one glyph.
#[derive(Debug)]
pub struct GlyphBitmap {
    /// Offset of the bitmap's left edge from the pen position.
    pub left: i32,
    /// Offset of the bitmap's top edge from the baseline (negative = above).
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// `width * height` coverage values, row by row.
    pub coverage: Box<[u8]>,
}

/// A colour emoji scaled to a text size.
#[derive(Debug)]
pub struct EmojiBitmap {
    /// Offset of the bitmap's left edge from the pen position.
    pub left: i32,
    /// Offset of the bitmap's top edge from the baseline (negative = above).
    pub top: i32,
    pub bitmap: Bitmap,
}

/// Glyph rasterising.
pub trait GlyphSource {
    /// The glyph for `ch`, rasterised with the pen at a horizontal offset of
    /// `subpixel / SUBPIXEL_STEPS` pixels. `None` if there is nothing to
    /// draw (whitespace, or no font has the character).
    fn glyph(&self, font: FontKey, px: f32, ch: char, subpixel: u8) -> Option<Rc<GlyphBitmap>>;

    /// Picture number `part` of an emoji cluster at text size `px`, with
    /// its advance. A cluster the font knows as a whole is one picture;
    /// one it does not (an unusual combination) is drawn as its parts,
    /// one after another. `None` past the last part, and for every part
    /// where [`FontMetrics::emoji_advance`] is `None`. The picture itself
    /// is `None` if it could not be decoded; the advance still counts.
    fn emoji(&self, px: f32, cluster: &str, part: usize) -> Option<(Option<Rc<EmojiBitmap>>, f32)>;
}

/// Everything painting needs: metrics to position text, glyphs to draw it.
pub trait FontBackend: FontMetrics + GlyphSource {
    /// The same object as plain metrics (for layout functions).
    fn metrics(&self) -> &dyn FontMetrics;
}

impl<T: FontMetrics + GlyphSource> FontBackend for T {
    fn metrics(&self) -> &dyn FontMetrics {
        self
    }
}
