//! What a desktop notification may show: the classic app's "notification
//! preview" setting and the rule that composes title and text from it.

use caute_domain::{Format, FormattedText};

/// How much of a message a notification shows. The classic app's
/// `NotificationPreviewMode`; its names are the stored values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationPreview {
    /// "Message text": contact and message.
    Message,
    /// "Contact name": only who wrote.
    Contact,
    /// "Hidden": neither who nor what.
    Hidden,
}

impl NotificationPreview {
    /// Every choice, in the order the classic app lists them.
    pub const ALL: [Self; 3] = [Self::Message, Self::Contact, Self::Hidden];

    /// Used when neither this program nor the classic app has a value.
    ///
    /// The classic default, `Message`. Notifications go to the desktop over
    /// D-Bus; the `notify-send` fallback (whose command line other local
    /// users could read) always sends text without content.
    pub const DEFAULT: Self = Self::Message;

    /// The stored value (the classic app's enum name).
    pub fn key(self) -> &'static str {
        match self {
            Self::Message => "MESSAGE",
            Self::Contact => "CONTACT",
            Self::Hidden => "HIDDEN",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key().eq_ignore_ascii_case(key.trim()))
    }

    /// The classic app's words for the choice.
    pub fn title(self) -> &'static str {
        match self {
            Self::Message => "Message text",
            Self::Contact => "Contact name",
            Self::Hidden => "Hidden",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Message => "Show contact and message",
            Self::Contact => "Show only contact",
            Self::Hidden => "Hide contact and message",
        }
    }
}

/// A notification ready to be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub text: String,
}

impl Notification {
    /// Composes a notification about a new message, as the classic desktop
    /// app does: secret text is never shown, and the preview setting decides
    /// whether the chat's name and the text appear. `profile` names a profile
    /// that is not the active one.
    pub fn compose(preview: NotificationPreview, profile: Option<&str>, chat_title: &str, text: &FormattedText) -> Self {
        let title = match preview {
            NotificationPreview::Hidden => "Contact hidden:".to_owned(),
            _ => chat_title.to_owned(),
        };
        let title = match profile {
            Some(profile) => format!("{title} (profile {profile})"),
            None => title,
        };
        let text = match preview {
            NotificationPreview::Message => without_secrets(text),
            _ => "new message".to_owned(),
        };
        Self { title, text }
    }
}

fn without_secrets(text: &FormattedText) -> String {
    text.0.iter().map(|span| if span.format == Format::Secret { "..." } else { span.text.as_str() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caute_domain::Span;

    fn text() -> FormattedText {
        FormattedText(vec![
            Span { text: "pin ".into(), format: Format::Plain },
            Span { text: "1234".into(), format: Format::Secret },
        ])
    }

    #[test]
    fn the_preview_decides_what_is_shown() {
        let shown = |mode| Notification::compose(mode, None, "Carol", &text());
        assert_eq!(shown(NotificationPreview::Message), Notification { title: "Carol".into(), text: "pin ...".into() });
        assert_eq!(shown(NotificationPreview::Contact), Notification { title: "Carol".into(), text: "new message".into() });
        assert_eq!(shown(NotificationPreview::Hidden), Notification { title: "Contact hidden:".into(), text: "new message".into() });
    }

    #[test]
    fn another_profile_is_named() {
        let shown = Notification::compose(NotificationPreview::Contact, Some("work"), "Bob", &text());
        assert_eq!(shown.title, "Bob (profile work)");
    }

    #[test]
    fn stored_values_are_the_classic_apps() {
        for mode in NotificationPreview::ALL {
            assert_eq!(NotificationPreview::from_key(mode.key()), Some(mode));
        }
        assert_eq!(NotificationPreview::from_key("CONTACT"), Some(NotificationPreview::Contact));
        assert_eq!(NotificationPreview::from_key("bogus"), None);
    }
}
