//! Who something belongs to, drawn: the avatar slot of a chat or a person
//! (a circle for a person, a rounded square for a group or the notes) and
//! the colour that tells people apart.
//!
//! Only drawing choices live here: which of the theme's person colours a
//! name gets is a stable pick by the name, like the avatar's own colour.
//! It must not word or decide anything.

use caute_ui::{Avatar, ImageSource, Paint};

/// Diameter of every avatar in this style (logical pixels).
pub const AVATAR: f32 = 30.0;
/// Corner of the square avatar of a group or the notes (not scaled by the
/// theme's corner factor).
const SQUARE: f32 = 7.0;

/// The person colour of `name` (the neutral helper every style shares).
pub use crate::view::person_paint::person_paint as colour;

/// The shape of an avatar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A person: a circle.
    Person,
    /// A group or the notes: a rounded square.
    Room,
}

impl Shape {
    /// From the kind prefix of a chat (`#` group, `*` notes, `@` contact).
    pub fn of_prefix(prefix: char) -> Self {
        if matches!(prefix, '#' | '*') {
            Self::Room
        } else {
            Self::Person
        }
    }
}

/// The quiet avatar: initials in `ink` on the band, or the picture.
pub fn avatar(name: &str, shape: Shape, ink: Paint, image: Option<ImageSource>) -> Avatar {
    let avatar = Avatar::new(name).size(AVATAR).quiet(ink).image(image);
    match shape {
        Shape::Person => avatar,
        Shape::Room => avatar.square(SQUARE),
    }
}
