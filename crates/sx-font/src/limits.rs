//! Bounds on what a font can make the reader do. Each is well above what
//! the fonts in use need (measured over some 2,900 installed
//! faces).

/// Units of work one glyph may cost: a point of a TrueType outline, or a
/// byte of a PostScript program, is one. Nested components and subroutines
/// can multiply without end, so nesting depth alone is no bound.
pub const GLYPH_WORK: u32 = 1 << 18;
/// What starting a component of a composite glyph costs of that.
pub(crate) const COMPONENT_WORK: u32 = 8;
/// Components inside components.
pub const COMPONENT_DEPTH: u8 = 16;
/// Subroutines inside subroutines (the format's own limit is 10).
pub const SUBROUTINE_DEPTH: u8 = 10;
/// Operands of a PostScript outline operator (the limit of `CFF2`).
pub const OPERANDS: usize = 513;
/// Ligatures, and sets of them, looked at in one font.
pub const LIGATURES: usize = 100_000;
/// Glyphs in one ligature.
pub const LIGATURE_GLYPHS: usize = 64;
/// Side of an emoji picture, in pixels.
pub const PICTURE_SIDE: u32 = 2048;
/// Side of a rasterised glyph, in pixels.
pub const MASK_SIDE: f32 = 4096.0;

/// What is left of [`GLYPH_WORK`] for the glyph being read.
pub(crate) struct Budget(u32);

impl Budget {
    pub fn for_glyph() -> Self {
        Self(GLYPH_WORK)
    }

    /// `None` once the glyph has cost too much.
    pub fn spend(&mut self, work: u32) -> Option<()> {
        self.0 = self.0.checked_sub(work)?;
        Some(())
    }
}
