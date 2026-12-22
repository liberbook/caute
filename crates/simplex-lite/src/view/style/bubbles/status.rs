//! The status bar: profile, network, the latest notice, unread total.

use sx_presentation::{Intent, StatusView};
use sx_ui::{row, Button, CrossAlign, Label, Paint, Panel, WidgetExt};

use crate::view::W;
use crate::msg::Msg;

pub fn bar(status: &StatusView, dark: bool) -> W {
    let (connected, total) = status.network;
    let (dot, network) = match (connected, total) {
        (_, 0) => (Paint::Muted, "no servers".to_owned()),
        (0, _) => (Paint::Danger, format!("offline · 0/{total} servers")),
        _ if connected < total => (Paint::Custom(sx_ui::draw::Color::hex(0xD9A021)), format!("{connected}/{total} servers")),
        _ => (Paint::Success, format!("{connected}/{total} servers")),
    };
    let profile = if status.profile.is_empty() { "no profile".to_owned() } else { status.profile.clone() };
    let mut line = row::<Msg>()
        .gap(10.0)
        .padding((10.0, 2.0))
        .align(CrossAlign::Center)
        .child(Button::new(profile).flat().on_click(|| Msg::Do(Intent::ShowProfiles)))
        .child(Panel::empty().width(8.0).height(8.0).background(dot).radius(4.0))
        .child(Label::new(network).size(12.0).muted())
        .flex(1, Label::new(status.notice.clone().unwrap_or_default()).size(12.5));
    if status.unread > 0 {
        line = line.child(Label::new(format!("{} unread", status.unread)).size(12.0).muted());
    }
    line = line.child(Button::new(if dark { "Light" } else { "Dark" }).flat().on_click(|| Msg::ToggleTheme));
    Panel::new(line).background(Paint::Surface).boxed()
}
