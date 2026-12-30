//! The colour that tells people apart, shared by the styles that use the
//! theme's first four person colours: the same name gets the same one in
//! the list, the header and the thread. Which slot a name gets is the
//! presentation layer's rule (`caute_presentation::grid::colour_slot`).
//!
//! A drawing choice only (which palette slot); it must not word or decide
//! anything, and it holds no style-specific shapes or sizes.

use caute_ui::Paint;

/// The person colour of `name`, one of four.
pub fn person_paint(name: &str) -> Paint {
    Paint::Person(caute_presentation::grid::colour_slot(name, 4))
}
