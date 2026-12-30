//! The file of a message as one line of text in the message's text
//! column: `- name 188M [open] [save]` for a file on this device,
//! `↓ name 2.3M [get]` for one to fetch (the only highlighted key),
//! `↓ name 2.3M ######.... 60% [stop]` while it comes; voice notes and
//! videos name their length. Every key is a link that does its action.
//!
//! The actions offered come from the view model (`FileLine::actions`) and
//! their words, in the key mode's manner, from `keymode::ActionWords`;
//! this module only draws them.

use caute_domain::MessageId;
use caute_presentation::conversation::{FileLine, FileStage, Media};
use caute_presentation::keymode::ActionWords;
use caute_presentation::MessageAction;
use caute_ui::{Paint, RichSpan};

use super::runs::{linked, LinkTarget};
use crate::msg::Msg;

/// Cells of the progress bar.
const BAR: usize = 10;

/// The bar of a transfer: filled and empty cells, in ASCII (a glyph a
/// monospace font may lack would break the grid).
fn bar(percent: u8) -> (String, String) {
    let filled = (usize::from(percent.min(100)) * BAR + 50) / 100;
    ("#".repeat(filled), ".".repeat(BAR - filled))
}

/// The spans of the file line, with its keys' targets appended to `links`.
pub fn line(id: MessageId, file: &FileLine, words: ActionWords, links: &mut Vec<LinkTarget>) -> Vec<RichSpan> {
    let waiting = file.actions.contains(&MessageAction::ReceiveFile) || matches!(file.stage, FileStage::Running { .. }) && file.incoming;
    // A no-break space: the mark stays with the name when it wraps.
    let glyph = if waiting { "↓\u{a0}" } else { "-\u{a0}" };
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
            let text = stage.words();
            if !text.is_empty() {
                spans.push(RichSpan::new(format!(" {text}")).color(Paint::Muted));
            }
        }
    }
    for action in &file.actions {
        // A file still to fetch is the one thing highlighted.
        let (key, paint) = match RichSpan::new(words.file(*action)) {
            key if *action == MessageAction::ReceiveFile => (key.bold(), Paint::Accent),
            key => (key, Paint::Muted),
        };
        spans.push(RichSpan::new("  "));
        spans.push(linked(key, paint, LinkTarget::Do(Msg::MessageAction(id, *action)), links));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use caute_presentation::KeyMode;

    fn file(actions: Vec<MessageAction>, stage: FileStage, incoming: bool) -> FileLine {
        FileLine {
            name: "kant.pdf".to_owned(),
            size: "2.3 MB".to_owned(),
            size_short: "2.3M".to_owned(),
            media: Media::File,
            incoming,
            stage,
            actions,
        }
    }

    fn text(spans: &[RichSpan]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn the_bar_takes_ten_ascii_cells() {
        assert_eq!(bar(60), ("######".to_owned(), "....".to_owned()));
        assert_eq!(bar(0).1.chars().count(), 10);
        assert_eq!(bar(100).0.chars().count(), 10);
    }

    #[test]
    fn a_file_to_fetch_has_an_arrow_a_local_one_a_dash() {
        let mut links = Vec::new();
        let words = ActionWords::new(KeyMode::Standard);
        let offered = line(MessageId(1), &file(vec![MessageAction::ReceiveFile], FileStage::Offered, true), words, &mut links);
        assert!(text(&offered).starts_with("↓\u{a0}kant.pdf 2.3M"), "{}", text(&offered));
        assert!(text(&offered).ends_with("[get]"));
        let local = file(vec![MessageAction::OpenFile, MessageAction::SaveFile], FileStage::Complete, true);
        let local = line(MessageId(1), &local, ActionWords::new(KeyMode::Vim), &mut links);
        assert!(text(&local).starts_with("-\u{a0}kant.pdf"));
        assert!(text(&local).contains("[o]pen") && text(&local).contains("[s]ave"));
        assert_eq!(links.len(), 3, "every key does its action");
    }
}
