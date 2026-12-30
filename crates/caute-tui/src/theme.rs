//! Colours and text styles, in one place.
//!
//! Nothing here assumes a dark terminal: text is drawn in the terminal's own
//! foreground, emphasis uses bold, dim and reverse video, and the few
//! colours are ones that read on both light and dark backgrounds. With
//! `NO_COLOR` set (or `--no-color`) no colour is sent at all, see
//! [`strip_colours`].

use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Cyan;

/// Whether colours are left out (`NO_COLOR`).
static MONOCHROME: AtomicBool = AtomicBool::new(false);

pub fn set_monochrome(on: bool) {
    MONOCHROME.store(on, Ordering::Relaxed);
}

pub fn is_monochrome() -> bool {
    MONOCHROME.load(Ordering::Relaxed)
}

/// Takes every colour out of a drawn frame, keeping what the colours said
/// in another way: a coloured background becomes reverse video, grey text
/// becomes dim text.
pub fn strip_colours(buf: &mut Buffer) {
    for cell in &mut buf.content {
        let mut modifier = cell.modifier;
        if cell.bg != Color::Reset {
            modifier |= Modifier::REVERSED;
        }
        if cell.fg == Color::DarkGray {
            modifier |= Modifier::DIM;
        }
        cell.fg = Color::Reset;
        cell.bg = Color::Reset;
        cell.modifier = modifier;
    }
}

pub fn plain() -> Style {
    Style::default()
}

pub fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

pub fn bold() -> Style {
    Style::default().add_modifier(Modifier::BOLD)
}

pub fn accent() -> Style {
    Style::default().fg(ACCENT)
}

pub fn title() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
}

pub fn danger() -> Style {
    Style::default().fg(Color::Red)
}

/// Marks that want attention. Magenta, because yellow cannot be read on a
/// light background.
pub fn warning() -> Style {
    Style::default().fg(Color::Magenta)
}

pub fn good() -> Style {
    Style::default().fg(Color::Green)
}

/// The row under the cursor in the pane or layer that has the focus.
pub fn selected() -> Style {
    Style::default().add_modifier(Modifier::REVERSED)
}

/// The row under the cursor of a pane without the focus: marked, but less
/// than the focused one, on any background.
pub fn selected_idle() -> Style {
    Style::default().add_modifier(Modifier::REVERSED | Modifier::DIM)
}

/// The status line: the terminal's own colours, reversed, so it is a bar on
/// a light background as well as on a dark one.
pub fn status_bar() -> Style {
    Style::default().add_modifier(Modifier::REVERSED)
}

pub fn badge(muted: bool) -> Style {
    if muted {
        Style::default().add_modifier(Modifier::REVERSED | Modifier::DIM)
    } else {
        Style::default().bg(Color::Blue).fg(Color::White).add_modifier(Modifier::BOLD)
    }
}

pub fn link() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::UNDERLINED)
}

/// A named colour of the message markdown. Black and white would vanish on
/// one of the two kinds of terminal background, so they stay the default.
pub fn named(colour: &str) -> Color {
    match colour {
        "red" => Color::Red,
        "green" => Color::Green,
        "blue" => Color::Blue,
        "yellow" => Color::Yellow,
        "cyan" => Color::Cyan,
        "magenta" => Color::Magenta,
        _ => Color::Reset,
    }
}

/// A stable colour for a member's name.
pub fn name_colour(name: &str) -> Color {
    const COLOURS: [Color; 5] = [Color::Green, Color::Magenta, Color::Blue, Color::Red, Color::Cyan];
    let sum: usize = name.bytes().map(usize::from).sum();
    COLOURS[sum % COLOURS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn without_colours_the_marks_survive_as_attributes() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        buf[(0, 0)].set_style(badge(false));
        buf[(1, 0)].set_style(dim());
        buf[(2, 0)].set_style(danger().add_modifier(Modifier::BOLD));
        strip_colours(&mut buf);
        assert!(buf.content.iter().all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset));
        assert!(buf[(0, 0)].modifier.contains(Modifier::REVERSED | Modifier::BOLD));
        assert!(buf[(1, 0)].modifier.contains(Modifier::DIM));
        assert_eq!(buf[(2, 0)].modifier, Modifier::BOLD);
    }

    #[test]
    fn no_style_paints_text_in_a_colour_that_assumes_the_background() {
        // White or black text is only ever used on a background of our own.
        for style in [plain(), dim(), bold(), accent(), title(), danger(), warning(), good(), selected(), selected_idle(), status_bar(), link()] {
            assert!(!matches!(style.fg, Some(Color::White | Color::Black)) && style.bg.is_none(), "{style:?}");
        }
        assert_eq!(named("white"), Color::Reset);
    }
}
