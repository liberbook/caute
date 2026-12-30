//! Reading fonts, and nothing else: what a font file says about characters,
//! widths, shapes, kerning and emoji pictures, and turning a shape into an
//! 8-bit coverage mask.
//!
//! * [`Face`] - one face of a font file, checked and indexed once when it is
//!   opened. It keeps the file's bytes (owned or borrowed, anything that is
//!   `AsRef<[u8]>`) and refers to its tables by position.
//! * [`OutlineSink`] - who receives the lines and curves of a glyph.
//!   [`Outline`] is the sink that keeps them, in a buffer that is reused.
//! * [`Rasterizer`] - fills an [`Outline`] at a size. It knows nothing of
//!   fonts.
//! * [`extract_face`] - one face of a collection as a file of its own.
//!
//! Which font to use, fallback, caches and synthetic styles belong to the
//! caller (`caute-draw`).
//!
//! # What is read
//!
//! | Table | What for | Limits |
//! |---|---|---|
//! | `cmap` | characters to glyphs | formats 0, 4, 6, 10, 12, 13 of the Unicode encodings; no variation selectors (14) |
//! | `head`, `maxp`, `hhea`, `hmtx`, `OS/2` | sizes and advances | horizontal writing only |
//! | `glyf`, `loca` | TrueType outlines | components placed by matching points are put at their origin |
//! | `CFF `, `CFF2` | PostScript outlines | no arithmetic operators, `FontMatrix` ignored |
//! | `kern` | pair kerning | formats 0, 2, 3 |
//! | `GPOS` | pair kerning, through [`Face::pair_positioning`] | feature `kern`, advance of the first glyph; the caller decides whether to use it |
//! | `GSUB` | ligatures ([`Face::ligatures`]) | every ligature lookup, whatever feature it belongs to |
//! | `sbix`, `CBDT`/`CBLC` | emoji pictures | PNG only, handed out as they are |
//!
//! Variable fonts are read at their default instance: `gvar`, `HVAR` and the
//! deltas in `CFF2` are not applied. There is no hinting and no shaping.
//!
//! # Fonts are not trusted
//!
//! The program is built with `panic = "abort"`, so a panic here would end it.
//! Every read is bounds-checked and returns an `Option`; positions are added
//! with saturating arithmetic, and a saturated position lies outside every
//! table. Work on one glyph is bounded by a budget ([`limits`]), and so are
//! nesting, picture sizes and the number of ligatures. The lints below keep
//! it so; `tests/` feeds the reader damaged fonts.

#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::string_slice,
        clippy::arithmetic_side_effects,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod bitmap;
mod cff;
mod cmap;
mod face;
mod glyf;
mod gpos;
mod gsub;
mod kern;
mod layout;
pub mod limits;
mod metrics;
mod outline;
mod raster;
mod read;
mod sfnt;

pub use bitmap::Picture;
pub use face::Face;
pub use gpos::PairPositioning;
pub use gsub::Ligature;
pub use outline::{Bounds, Command, Outline, OutlineSink, Point};
pub use raster::{Mask, Rasterizer};
pub use sfnt::{extract_face, face_count, FontError};

/// Number of a glyph in its font. 0 is the "missing glyph" box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct GlyphId(pub u16);
