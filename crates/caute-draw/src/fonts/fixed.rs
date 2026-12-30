use std::rc::Rc;

use super::{EmojiBitmap, FontKey, FontMetrics, GlyphBitmap, GlyphSource, VMetrics};

/// A font that needs no font files: every character is a box of a known
/// width. For tests of layout and widgets, whose results then do not
/// depend on which fonts are installed.
///
/// Advances at size `px`: narrow characters (ASCII, Latin, Cyrillic...)
/// `px / 2`, wide ones (CJK, emoji) `px`, combining marks and invisible
/// characters 0. Bold adds nothing; monospace is the same. Ascent is
/// `0.8 px`, descent `0.2 px`. No kerning, no colour emoji.
#[derive(Debug, Clone, Copy, Default)]
pub struct FixedFonts;

impl FixedFonts {
    fn is_wide(ch: char) -> bool {
        matches!(ch as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F000..=0x1FAFF | 0x20000..=0x3FFFD)
    }

    fn is_zero_width(ch: char) -> bool {
        ch.is_control()
            || matches!(ch as u32, 0xAD | 0x300..=0x36F | 0x200B..=0x200F | 0x2060 | 0xFE00..=0xFE0F
                | 0xFEFF | 0x1F3FB..=0x1F3FF | 0xE0000..=0xE0FFF | 0x900..=0x903 | 0x93A..=0x94F
                | 0x610..=0x61A | 0x64B..=0x65F | 0x20D0..=0x20FF)
    }
}

impl FontMetrics for FixedFonts {
    fn v_metrics(&self, _font: FontKey, px: f32) -> VMetrics {
        VMetrics { ascent: px * 0.8, descent: px * 0.2 }
    }

    fn advance(&self, _font: FontKey, px: f32, ch: char) -> f32 {
        if Self::is_zero_width(ch) {
            0.0
        } else if Self::is_wide(ch) {
            px
        } else {
            px * 0.5
        }
    }

    fn kerning(&self, _font: FontKey, _px: f32, _left: char, _right: char) -> f32 {
        0.0
    }

    fn emoji_advance(&self, _px: f32, _cluster: &str) -> Option<f32> {
        None
    }
}

impl GlyphSource for FixedFonts {
    fn glyph(&self, font: FontKey, px: f32, ch: char, _subpixel: u8) -> Option<Rc<GlyphBitmap>> {
        if ch.is_whitespace() {
            return None;
        }
        // A solid box from the x-height down to the baseline, one pixel
        // narrower than the advance so neighbours stay apart.
        let width = (self.advance(font, px, ch) - 1.0).max(0.0) as u32;
        let height = (px * 0.5).max(1.0) as u32;
        (width > 0).then(|| {
            Rc::new(GlyphBitmap {
                left: 0,
                top: -(height as i32),
                width,
                height,
                coverage: vec![255; (width * height) as usize].into_boxed_slice(),
            })
        })
    }

    fn emoji(&self, _px: f32, _cluster: &str, _part: usize) -> Option<(Option<Rc<EmojiBitmap>>, f32)> {
        None
    }
}
