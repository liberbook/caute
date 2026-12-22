//! The file of a message as one line of text in the message's text
//! column: `▸ name 188M [o]pen [s]ave`, `▾ name 2.3M [g]et` (the only
//! highlighted key), `▾ name 2.3M ██████░░░░ 60% [cancel]` while it comes;
//! voice notes and videos name their length. Every key is a link that
//! does its action.
//!
//! The actions offered come from the view model (`FileLine::actions`) and
//! the letters from `keymode::file_letter`; this module only draws them.

use sx_domain::MessageId;
use sx_presentation::conversation::{FileLine, FileStage, Media};
use sx_presentation::keymode::{file_letter, NORMAL_KEYS};
use sx_presentation::MessageAction;
use sx_ui::{Paint, RichSpan};

use super::runs::{linked, LinkTarget};
use crate::msg::Msg;

/// Cells of the progress bar.
const BAR: usize = 10;

/// The word of a file action with its key in brackets: `[o]pen`. The word
/// is the first of the key's binding (`open file` → `open`); an action
/// without a key is its label's first word in brackets (`[cancel]`).
pub fn key_word(action: MessageAction) -> String {
    let word = |words: &str| words.split(' ').next().unwrap_or_default().to_lowercase();
    match file_letter(action) {
        Some(letter) => {
            let words = NORMAL_KEYS.iter().find(|binding| binding.key == Some(letter)).map_or("", |binding| binding.words);
            let word = word(words);
            match word.strip_prefix(letter) {
                Some(rest) => format!("[{letter}]{rest}"),
                None => format!("[{letter}]{word}"),
            }
        }
        None => format!("[{}]", word(action.label())),
    }
}

/// The bar of a transfer: filled and empty cells.
fn bar(percent: u8) -> (String, String) {
    let filled = (usize::from(percent.min(100)) * BAR + 50) / 100;
    ("█".repeat(filled), "░".repeat(BAR - filled))
}

/// The spans of the file line, with its keys' targets appended to `links`.
pub fn line(id: MessageId, file: &FileLine, links: &mut Vec<LinkTarget>) -> Vec<RichSpan> {
    let waiting = file.actions.contains(&MessageAction::ReceiveFile) || matches!(file.stage, FileStage::Running { .. });
    let glyph = if waiting { "▾ " } else { "▸ " };
    let mut spans = vec![RichSpan::new(glyph).color(Paint::Muted)];
    match &file.media {
        Media::Voice { length } => {
            spans.push(RichSpan::new("voice "));
            spans.push(RichSpan::new(length.clone()).color(Paint::Muted));
        }
        Media::Video { length } => {
            spans.push(RichSpan::new(file.name.clone()));
            spans.push(RichSpan::new(format!(" {} {length}", file.size_short)).color(Paint::Muted));
        }
        Media::File | Media::Image => {
            spans.push(RichSpan::new(file.name.clone()));
            spans.push(RichSpan::new(format!(" {}", file.size_short)).color(Paint::Muted));
        }
    }
    match &file.stage {
        FileStage::Running { percent } => {
            let (full, empty) = bar(*percent);
            spans.push(RichSpan::new(" "));
            spans.push(RichSpan::new(full).color(Paint::Accent));
            spans.push(RichSpan::new(empty).color(Paint::Muted));
            spans.push(RichSpan::new(format!(" {}", file.stage.words())).color(Paint::Muted));
        }
        FileStage::Failed(_) => spans.push(RichSpan::new(format!(" {}", file.stage.words())).color(Paint::Danger)),
        stage => {
            let words = stage.words();
            if !words.is_empty() {
                spans.push(RichSpan::new(format!(" {words}")).color(Paint::Muted));
            }
        }
    }
    for action in &file.actions {
        // A file still to fetch is the one thing highlighted.
        let (key, paint) = match RichSpan::new(key_word(*action)) {
            key if *action == MessageAction::ReceiveFile => (key.bold(), Paint::Accent),
            key => (key, Paint::Muted),
        };
        spans.push(RichSpan::new(" "));
        spans.push(linked(key, paint, LinkTarget::Do(Msg::MessageAction(id, *action)), links));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_bracketed_on_their_letter() {
        assert_eq!(key_word(MessageAction::OpenFile), "[o]pen");
        assert_eq!(key_word(MessageAction::SaveFile), "[s]ave");
        assert_eq!(key_word(MessageAction::ReceiveFile), "[g]et");
        assert_eq!(key_word(MessageAction::CancelFile), "[x]stop", "as the design writes it");
    }

    #[test]
    fn the_bar_takes_ten_cells() {
        assert_eq!(bar(60), ("██████".to_owned(), "░░░░".to_owned()));
        assert_eq!(bar(0).1.chars().count(), 10);
        assert_eq!(bar(100).0.chars().count(), 10);
    }
}
