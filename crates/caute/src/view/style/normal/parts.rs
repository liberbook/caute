//! Small pieces of the soft look shared by the parts of the screen: the
//! band with an accent edge of a current row, a line between rules, key
//! hints, the radius conversion. Pure drawing; no words of their own.

use caute_presentation::keymode::KeyHint;
use caute_ui::{key_cap, row, CrossAlign, Label, Paint, Panel, Separator, Widget, WidgetExt};

use super::edge::Edged;
use crate::msg::Msg;
use crate::view::W;

/// The theme multiplies every Panel/Pressable radius by its corner factor
/// (0.6 in the soft look); the design's pixels divided by it.
pub fn radius(design_px: f32) -> f32 {
    design_px / 0.6
}

/// Size of the monospace small text: times, sizes, the status line.
pub const SMALL: f32 = 12.0;

/// How a row is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Plain,
    /// The current one: band and a 2 px accent edge at the start.
    Current,
    /// Under the cursor or picked, without being the current one: band only.
    Band,
    /// Part of a multi-selection: the selection colour.
    Picked,
}

/// `child` on its mark, with the 2 px edge every row keeps (transparent
/// unless current) so rows line up whatever their mark.
pub fn marked(child: impl Widget<Msg> + 'static, mark: Mark, padding: [f32; 4]) -> W {
    let (fill, edge) = match mark {
        Mark::Plain => (Paint::None, Paint::None),
        Mark::Current => (Paint::Band, Paint::Accent),
        Mark::Band => (Paint::Band, Paint::None),
        Mark::Picked => (Paint::Selection, Paint::None),
    };
    Edged::new(Panel::new(child).padding(padding).boxed(), fill, edge, radius(6.0)).boxed()
}

/// A line of small monospace words between two rules (the day line).
pub fn between_rules(label: Label) -> W {
    row::<Msg>()
        .gap(10.0)
        .align(CrossAlign::Center)
        .flex(1, Separator::horizontal())
        .child(label)
        .flex(1, Separator::horizontal())
        .boxed()
}

/// One key hint: its key caps and dim words.
pub fn key_hint(hint: &KeyHint) -> W {
    let mut line = row::<Msg>().gap(2.0).align(CrossAlign::Center);
    for keys in &hint.keys {
        line = line.child(key_cap(keys));
    }
    line.child(Label::new(format!(" {}", hint.words)).size(SMALL).mono().muted()).boxed()
}
