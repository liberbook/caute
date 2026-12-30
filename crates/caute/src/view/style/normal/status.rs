//! The status bar across the window: on the band, a rule above, monospace
//! 12 px. The vim mode label, the chat, `unread N`, one dot per server, the
//! notice, the key hints and `keys: vim · standard` (a click picks).
//!
//! Draws the `Status` view model; the hints and words come worded from the
//! presentation layer, the key mode is changed only through an intent.

use caute_presentation::{AppearanceIntent, Intent, KeyMode};
use caute_ui::{column, row, CrossAlign, Label, Paint, Panel, Pressable, Separator, WidgetExt};

use super::wrappers::FitOrHide;
use super::parts::{key_hint, SMALL};
use super::Status;
use crate::msg::Msg;
use crate::view::{boxed, W};

fn mono(words: impl Into<String>) -> Label {
    Label::new(words).size(SMALL).mono()
}

/// `servers ●●●●`: an accent dot for each server answering, dim for the rest.
fn servers((connected, total): (u32, u32)) -> W {
    let line = row::<Msg>().gap(7.0).align(CrossAlign::Center).child(mono("servers"));
    if total == 0 {
        return line.child(mono("none").muted()).boxed();
    }
    if total > 8 {
        return line.child(mono(format!("{connected}/{total}")).bold().color(Paint::Accent)).boxed();
    }
    let up = "●".repeat(connected as usize);
    let down = "●".repeat(total.saturating_sub(connected) as usize);
    let paint = if connected == 0 { Paint::Danger } else { Paint::Accent };
    line.child(row::<Msg>().child(mono(up).bold().color(paint)).child(mono(down).muted())).boxed()
}

/// `keys: vim · standard`, the current one bold; a click offers the choice.
fn keys(mode: KeyMode) -> W {
    let word = |words: &str, current: bool| if current { mono(words).bold() } else { mono(words).muted() };
    let line = row::<Msg>()
        .gap(7.0)
        .align(CrossAlign::Center)
        .child(mono("keys:").muted())
        .child(word("vim", mode == KeyMode::Vim))
        .child(mono("·").muted())
        .child(word("standard", mode == KeyMode::Standard));
    Pressable::new(Panel::new(line).padding((4.0, 0.0)))
        .no_highlight()
        .on_click(|| Msg::Do(Intent::Appearance(AppearanceIntent::ShowKeyModeMenu)))
        .boxed()
}

pub fn bar(status: &Status) -> W {
    let line_view = &status.line;
    let mut line = row::<Msg>().gap(16.0).padding([0.0, 4.0, 14.0, 4.0]).align(CrossAlign::Center);
    match line_view.mode {
        Some(mode) => {
            let label = mono(mode).bold().color(Paint::OnAccent);
            line = line.child(Panel::new(label).padding((10.0, 0.0)).background(Paint::Accent));
        }
        None => line = line.child(Panel::empty().width(0.0)),
    }
    if !line_view.pending.is_empty() {
        line = line.child(mono(&line_view.pending).bold().color(Paint::Accent));
    }
    // The open chat's name; the profile while none is open.
    let (name, action) = match &line_view.chat {
        Some((_, title)) => (title.clone(), Intent::ShowChatInfo(None)),
        None => (line_view.profile.clone(), Intent::ShowProfiles),
    };
    if !name.is_empty() {
        line = line.child(Pressable::new(mono(name)).no_highlight().on_click(move || Msg::Do(action.clone())));
    }
    if line_view.unread > 0 {
        line = line.child(row::<Msg>().gap(7.0).child(mono("unread")).child(mono(line_view.unread.to_string()).bold().color(Paint::Accent)));
    }
    line = line.child(boxed(servers(line_view.servers)));
    // A notice stands where the hints are while it is shown; the hints
    // leave a window too narrow for them.
    match &line_view.notice {
        Some(notice) => line = line.flex(1, Label::new(notice).size(12.5).max_lines(1)),
        None => {
            let mut hints = row::<Msg>().gap(16.0).align(CrossAlign::Center);
            for hint in &line_view.hints {
                hints = hints.child(boxed(key_hint(hint)));
            }
            line = line.flex(1, FitOrHide::new(hints.boxed()));
        }
    }
    line = line.child(boxed(keys(line_view.keys)));
    column::<Msg>().child(Separator::horizontal()).child(Panel::new(line).background(Paint::Band)).boxed()
}
