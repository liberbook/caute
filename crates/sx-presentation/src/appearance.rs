//! The two appearance settings a window front end offers: the interface
//! style and the key mode. Plain values with their preference words; the
//! presenter keeps the current ones and the settings sheet offers them.
//!
//! Must not know how a style looks: that is each front end's business.

/// The preference behind "Interface style" (window client).
pub const PREF_UI_STYLE: &str = "gui.ui_style";
/// The preference that came before it, read once as a hint.
pub const PREF_MESSAGE_DENSITY: &str = "gui.message_density";
/// The preference behind "Keys".
pub const PREF_KEY_MODE: &str = "gui.key_mode";
/// The window's colours (`light` or `dark`).
pub const PREF_THEME: &str = "gui.theme";

/// How the whole window is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UiStyle {
    /// Avatars, sans-serif text, flat message blocks (the soft terminal design).
    #[default]
    Normal,
    /// One monospace grid, a prompt, a status line (the terminal design).
    Minimal,
}

impl UiStyle {
    pub const ALL: [Self; 2] = [Self::Normal, Self::Minimal];

    /// The stored style; a word that names none (`bubbles`, a style since
    /// removed) is [`UiStyle::Normal`]. Without a stored word the old
    /// density setting decides: `compact` was the flat lines `minimal`
    /// replaces, anything else is [`UiStyle::Normal`].
    pub fn from_preferences(style: Option<&str>, density: Option<&str>) -> Self {
        match (style, density) {
            (Some(word), _) => Self::from_word(word).unwrap_or_default(),
            (None, Some("compact")) => Self::Minimal,
            (None, _) => Self::Normal,
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.word() == word)
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Minimal => "minimal",
        }
    }

    /// The words of the settings menu.
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal: avatars and flat messages",
            Self::Minimal => "Minimal: one monospace grid, like a terminal",
        }
    }
}

/// How keys work in the main screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyMode {
    /// As in any chat program: type in the field, Enter sends.
    #[default]
    Standard,
    /// Modal keys: NORMAL to move and act, INSERT to write.
    Vim,
}

impl KeyMode {
    pub const ALL: [Self; 2] = [Self::Standard, Self::Vim];

    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.word() == word)
    }

    pub fn from_preference(value: Option<&str>) -> Self {
        value.and_then(Self::from_word).unwrap_or_default()
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Vim => "vim",
        }
    }

    /// The word of a key switch: `std`, `vim`.
    pub fn short(self) -> &'static str {
        match self {
            Self::Standard => "std",
            Self::Vim => "vim",
        }
    }

    /// The other mode, for a switch between the two.
    pub fn other(self) -> Self {
        match self {
            Self::Standard => Self::Vim,
            Self::Vim => Self::Standard,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard: type in the field, Enter sends",
            Self::Vim => "Vim: NORMAL to move and act, i to write, Esc to leave",
        }
    }
}

/// What a front end that offers the choice draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Appearance {
    pub style: UiStyle,
    pub keys: KeyMode,
    pub dark: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_density_is_a_hint_only_without_a_style() {
        assert_eq!(UiStyle::from_preferences(None, None), UiStyle::Normal);
        assert_eq!(UiStyle::from_preferences(None, Some("compact")), UiStyle::Minimal);
        assert_eq!(UiStyle::from_preferences(None, Some("comfortable")), UiStyle::Normal);
        assert_eq!(UiStyle::from_preferences(Some("bubbles"), None), UiStyle::Normal, "a style since removed");
        assert_eq!(UiStyle::from_preferences(Some("bubbles"), Some("compact")), UiStyle::Normal);
        assert_eq!(UiStyle::from_preferences(Some("normal"), Some("compact")), UiStyle::Normal);
        assert_eq!(UiStyle::from_preferences(Some("nonsense"), None), UiStyle::Normal);
        for style in UiStyle::ALL {
            assert_eq!(UiStyle::from_word(style.word()), Some(style));
        }
        assert_eq!(KeyMode::from_preference(Some("vim")), KeyMode::Vim);
        assert_eq!(KeyMode::from_preference(Some("emacs")), KeyMode::Standard);
        assert_eq!(KeyMode::default(), KeyMode::Standard, "standard keys unless chosen");
        assert_eq!((KeyMode::Standard.short(), KeyMode::Vim.short()), ("std", "vim"));
        assert_eq!(KeyMode::Vim.other(), KeyMode::Standard);
        assert_eq!(KeyMode::Standard.other(), KeyMode::Vim);
    }
}
