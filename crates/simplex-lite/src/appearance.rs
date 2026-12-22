//! Keeping the window in step with the chosen appearance: the interface
//! style, the key mode and the colours.
//!
//! When the presenter's [`sx_presentation::Appearance`] changes (a setting,
//! a slash command, a key), this sets the theme, swaps the style and has
//! what was built for the old appearance built again. It must not decide
//! or keep the appearance itself: the presenter owns the choice and saves
//! it; this only follows it. It is a child of the shell (declared there)
//! so it can reach the shell's drawing state.

use sx_ui::draw::Theme;
use sx_ui::{RowAlign, Ui};

use super::{List, Shell};
use crate::msg::{self, Msg};
use crate::view::style;

impl Shell {
    /// The style, key mode or colours changed (a setting, a command, a
    /// key): the theme follows, and what was built for the old ones is
    /// built again. A new style rebuilds the whole screen; the open chat
    /// stays open and keeps the message at the top of the view.
    pub(super) fn reconcile_appearance(&mut self, ui: &mut Ui<Msg>) {
        let now = self.presenter.appearance();
        let Some(before) = self.appearance.replace(now) else {
            self.style = style::for_setting(now.style);
            self.apply_theme(now, ui);
            return;
        };
        if before == now {
            return;
        }
        if before.style != now.style {
            self.style = style::for_setting(now.style);
            let top = ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows().start);
            self.apply_theme(now, ui);
            self.rebuild_screen(ui);
            self.reconcile_main_now(ui);
            if let Some(top) = top {
                ui.with::<List, _>(msg::MESSAGES, |list| list.scroll_to(top, RowAlign::Top));
            }
            return;
        }
        if before.dark != now.dark {
            self.apply_theme(now, ui);
        }
        if before.keys != now.keys {
            self.shared.keys.set(now.keys);
            ui.with::<List, _>(msg::MESSAGES, List::invalidate_all);
            self.drawn.composer = None;
            self.drawn.status = None;
        }
    }

    fn apply_theme(&mut self, appearance: sx_presentation::Appearance, ui: &mut Ui<Msg>) {
        let scale = ui.theme().scale;
        ui.set_theme(Theme::of(self.style.look(), appearance.dark).with_scale(scale));
        self.shared.keys.set(appearance.keys);
        self.drawn.status = None;
    }
}
