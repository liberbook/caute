//! The status bar: profile, network, the latest notice, unread total.

use sx_presentation::{Intent, NetworkHealth, StatusView};
use sx_ui::{row, Button, CrossAlign, Label, Paint, Panel, WidgetExt};

use crate::view::W;
use crate::msg::Msg;

pub fn bar(status: &StatusView) -> W {
    let dot = match status.network_health() {
        NetworkHealth::NoServers => Paint::Muted,
        NetworkHealth::Offline => Paint::Danger,
        NetworkHealth::Partial => Paint::Warning,
        NetworkHealth::Connected => Paint::Success,
    };
    let mut line = row::<Msg>()
        .gap(10.0)
        .padding((10.0, 2.0))
        .align(CrossAlign::Center)
        .child(Button::new(status.profile_text()).flat().on_click(|| Msg::Do(Intent::ShowProfiles)))
        .child(Panel::empty().width(8.0).height(8.0).background(dot).radius(4.0))
        .child(Label::new(status.network_text()).size(12.0).muted())
        .flex(1, Label::new(status.notice.clone().unwrap_or_default()).size(12.5));
    if let Some(unread) = status.unread_text() {
        line = line.child(Label::new(unread).size(12.0).muted());
    }
    line = line.child(Button::new(status.theme_toggle).flat().on_click(|| Msg::ToggleTheme));
    Panel::new(line).background(Paint::Surface).boxed()
}
