//! The interface style, key mode and colours: their menus, and keeping a
//! choice as a setting.
//!
//! It only changes [`crate::appearance::Appearance`]; the front end reads it
//! at its next sync and redraws. It does nothing where the front end offers
//! no appearance (the presenter then has none).

use super::Presenter;
use crate::appearance::{Appearance, KeyMode, UiStyle, PREF_KEY_MODE, PREF_THEME, PREF_UI_STYLE};
use crate::intent::{AppearanceIntent as A, Intent};
use crate::modal::{Menu, MenuItem, Modal};

impl Presenter {
    pub(crate) fn appearance_intent(&mut self, intent: A) {
        match intent {
            A::ShowStyleMenu => {
                let items = UiStyle::ALL.into_iter().map(|style| MenuItem::new(style.label(), Intent::Appearance(A::SetStyle(style)))).collect();
                self.push(Modal::Menu(Menu::new("Interface style", items)));
            }
            A::ShowKeyModeMenu => {
                let items = KeyMode::ALL.into_iter().map(|mode| MenuItem::new(mode.label(), Intent::Appearance(A::SetKeyMode(mode)))).collect();
                self.push(Modal::Menu(Menu::new("Keys", items)));
            }
            A::SetStyle(style) => self.change_appearance(PREF_UI_STYLE, style.word(), move |look| look.style = style),
            A::SetKeyMode(keys) => {
                self.pending_keys = crate::keymode::Pending::None;
                self.change_appearance(PREF_KEY_MODE, keys.word(), move |look| look.keys = keys);
            }
            A::SetTheme { dark } => self.change_appearance(PREF_THEME, if dark { "dark" } else { "light" }, move |look| look.dark = dark),
            A::ToggleTheme => {
                let dark = !self.appearance().dark;
                self.appearance_intent(A::SetTheme { dark });
            }
        }
    }

    /// Changes the style, key mode or colours (only where the front end
    /// offers them) and keeps the choice in `key`. The front end sees the
    /// change in [`Presenter::appearance`] at its next sync, as it sees
    /// every other change.
    fn change_appearance(&mut self, key: &'static str, word: &'static str, change: impl FnOnce(&mut Appearance)) {
        let Some(appearance) = &mut self.appearance else {
            return;
        };
        change(appearance);
        self.refresh_sheets();
        self.ask(move |app, _| app.save_setting().execute(key, word));
    }
}
