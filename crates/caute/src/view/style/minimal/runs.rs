//! The terminal inking of formatted text: links underlined, snippets on
//! the band (the accent is kept for what needs the user), small text dim. The run splitting itself is shared
//! (`view::formatted`).

use caute_ui::Paint;

pub use crate::view::formatted::{linked, runs, LinkTarget};
use crate::view::formatted::Ink;

/// The minimal style's ink.
pub const INK: Ink = Ink { link: |run| run.underline(), code: |run| run.code(), small: |run| run.color(Paint::Muted), cyan: Paint::Person(3) };
