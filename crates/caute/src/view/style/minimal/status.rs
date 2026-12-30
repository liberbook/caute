//! The status line on the band: with vim keys the mode inverted
//! (`NORMAL`), the pending keys and the current message's author in full;
//! then `srv 4/4` (plain text), `unread 3`, the latest notice, two or
//! three hints (`ctrl+k find`), the key switch `keys std·vim` and the
//! clock. When the line is short of room the hints go first, then the
//! author, then the key switch; the clock always stays.
//!
//! It draws `StatusLine` / `StatusView`; it holds no key-mode state (the
//! mode, hints and words come in the line).

use caute_presentation::{AppearanceIntent, Intent, KeyMode, StatusLine};
use caute_ui::{Label, Paint, Panel, Pressable, RichSpan, RichText, WidgetExt};

use super::chat_list::SMALL;
use super::grid::{Col, Grid};
use super::Status;
use crate::msg::Msg;
use crate::view::W;

/// Which columns give way first, as tiers of `Grid::optional_at`.
const HINTS: u8 = 1;
const AUTHOR: u8 = 2;
const SWITCH: u8 = 3;

fn text(spans: Vec<RichSpan>) -> RichText<Msg> {
    RichText::new(spans.into_iter().map(|span| span.size(SMALL / 14.0)).collect()).max_lines(1)
}

/// `keys std·vim`, the mode in use bold; a click switches to the other.
fn key_switch(keys: KeyMode) -> Pressable<Msg> {
    let word = |mode: KeyMode| {
        let span = RichSpan::new(mode.short());
        if mode == keys { span.bold() } else { span.color(Paint::Muted) }
    };
    let words = text(vec![
        RichSpan::new("keys ").color(Paint::Muted),
        word(KeyMode::Standard),
        RichSpan::new("·").color(Paint::Muted),
        word(KeyMode::Vim),
    ]);
    let other = keys.other();
    Pressable::new(words).no_highlight().on_click(move || Msg::Do(Intent::Appearance(AppearanceIntent::SetKeyMode(other))))
}

pub fn bar(status: &Status) -> W {
    let line: &StatusLine = &status.line;
    let mut grid = Grid::new().gap(2).pad(3.0, 3.0).background(Paint::Band);
    grid = match line.mode {
        Some(mode) => {
            // Inverted, one cell on each side.
            // A panel, not a nested grid: a grid takes all the width it is given.
            let mode = Panel::new(Label::new(mode).size(SMALL).bold().color(Paint::Background)).padding((7.0, 0.0)).background(Paint::Text);
            grid.sides(0, 2).col(Col::Fit, mode)
        }
        None => grid.sides(2, 2),
    };
    if !line.pending.is_empty() {
        grid = grid.col(Col::Fit, Label::new(&line.pending).size(SMALL).bold());
    }
    if let Some(author) = &line.author {
        grid = grid.optional_at(AUTHOR, Label::new(author).size(SMALL));
    }
    let (up, total) = line.servers;
    grid = grid.col(Col::Fit, Label::new(format!("srv {up}/{total}")).size(SMALL)).col(
        Col::Fit,
        text(vec![RichSpan::new("unread "), RichSpan::new(line.unread.to_string()).color(Paint::Accent).bold()]),
    );
    let notice = status.view.notice.clone().or_else(|| line.notice.clone()).unwrap_or_default();
    grid = grid.col(Col::Fill(None), Label::new(notice).size(SMALL));
    for hint in &line.terminal_hints {
        grid = grid.optional_at(HINTS, Label::new(hint).size(SMALL).muted());
    }
    grid.optional_at(SWITCH, key_switch(line.keys)).col(Col::Fit, Label::new(&line.clock).size(SMALL)).boxed()
}
