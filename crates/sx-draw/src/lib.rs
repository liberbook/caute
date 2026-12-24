//! CPU drawing for the graphical client.
//!
//! Paints into a plain `&mut [u32]` of `0x00RRGGBB` pixels, the format
//! window systems hand out for software presentation. No GPU, no retained
//! scene: a window of chat is a few thousand glyph blits, which takes about
//! a millisecond and keeps the process small.
//!
//! * [`Canvas`] - the pixel buffer and its primitive operations, with a
//!   clip stack.
//! * [`FontSet`] behind [`FontMetrics`] / [`GlyphSource`] - system fonts
//!   with fallback, synthetic bold and italic, colour emoji, bounded caches.
//! * [`TextLayout`] - styled text broken into lines, with hit testing and
//!   caret and selection geometry; [`segment`] has the caret-movement rules.
//! * [`draw_wave`] - the wavy line under marked text.
//! * [`Bitmap`], [`decode_image`], [`ImageCache`] - pictures.
//! * [`Theme`] - colours and the display scale.
//! * [`encode_png`] / [`write_png`] - the headless path: paint into a
//!   `Vec<u32>` and save it.
//!
//! This crate knows nothing about chat or widgets.
//!
//! The canvas, the font lookup and its on-disk cache, the glyph cache and
//! the PNG writer started as copies of the `render` and `fonts` crates of
//! an earlier program of the same author (MIT OR Apache-2.0) and were
//! adapted here.
//!
//! Known limit: there is no text shaping. Latin, Greek, Cyrillic, CJK and
//! emoji (including flags, skin tones and joined sequences, which are
//! looked up in the emoji font's ligature table) draw correctly; Arabic
//! and Indic scripts are drawn letter by letter, left to right, without
//! joining or reordering.

mod canvas;
mod fonts;
mod geom;
mod image;
pub mod segment;
mod text;
mod theme;
mod wave;

pub use canvas::{shape_mask, Canvas};
pub use fonts::{
    system_font_cache, CachedLocator, Chain, EmbeddedFont, EmojiBitmap, Family, FixedFonts, FontBackend,
    FontFile, FontKey, FontLocator, FontMetrics, FontNames, FontQuery, FontSet, FontSource, Fontconfig,
    GlyphBitmap, GlyphSource, VMetrics, SUBPIXEL_STEPS,
};
pub use geom::{Point, Rect, Size};
pub use image::{
    base64_decode, decode_data_uri, decode_image, encode_png, fit_size, hash_bytes, image_size, write_png, Bitmap,
    Fit, ImageCache, ImageKey,
};
pub use text::{cell_count, cell_width, Align, Caret, LineInfo, Span, StyledText, TextLayout, TextOptions, TextStyle};
pub use theme::{Color, Look, Theme};
pub use wave::{draw_wave, wave_height};
