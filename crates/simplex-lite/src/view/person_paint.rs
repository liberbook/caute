//! The colour that tells people apart, shared by every style: the same name
//! gets the same one of the theme's four person colours in the list, the
//! header and the thread.
//!
//! A drawing choice only (which palette slot); it must not word or decide
//! anything, and it holds no style-specific shapes or sizes.

use sx_ui::Paint;

/// The person colour of `name`.
pub fn person_paint(name: &str) -> Paint {
    // FNV-1a: stable across runs and platforms.
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    Paint::Person((hash % 4) as u8)
}
