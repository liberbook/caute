//! The terminal inking of formatted text: links underlined, snippets in
//! the accent, small text dim. The run splitting itself is shared
//! (`view::formatted`).

use sx_ui::Paint;

pub use crate::view::formatted::{linked, runs, LinkTarget};
use crate::view::formatted::Ink;

/// The minimal style's ink.
pub const INK: Ink = Ink { link: |run| run.underline(), code: |run| run.color(Paint::Accent), small: |run| run.color(Paint::Muted), cyan: Paint::Person(3) };
