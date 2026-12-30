//! The picture of a message shown whole over the window: the same in every
//! style.

use caute_ui::{ImageSource, Image, Panel, Place, Pressable, WidgetExt};

use super::W;
use crate::msg::Msg;

/// A picture over the whole window: as large as fits, never larger than
/// it is. A click beside it closes it; the picture itself sits in `slot`
/// so that the whole one can take the preview's place once it is read.
pub fn picture_layer(picture: ImageSource, slot: caute_ui::Id) -> W {
    let mut holder = caute_ui::Slot::new(caute_ui::spacer::<Msg>()).with_id(slot);
    holder.set_boxed(picture_view(picture));
    let backdrop = Panel::new(holder).align(Place::Center, Place::Center).padding(16.0);
    Pressable::new(backdrop).no_highlight().on_click(|| Msg::ClosePicture).boxed()
}

/// The picture inside [`picture_layer`]; a click on it keeps it open.
pub fn picture_view(picture: ImageSource) -> W {
    let image = Image::new(picture).max_size(100_000.0, 100_000.0).radius(6.0);
    Pressable::new(image).no_highlight().on_click(|| Msg::Wake).boxed()
}

