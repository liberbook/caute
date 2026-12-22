//! Headless tests of the minimal style's grid: columns on whole cells,
//! the name right-aligned in its six, wrapping under the text column
//! only, the 84-cell cap, wide characters on two cells, blank time and
//! name in a run, and real rows for read-as-shown.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sx_application::testing::FakeBackend;
use sx_application::App;
use sx_domain::{FormattedText, MessageId};
use sx_presentation::conversation::{DeliveryMark, MessageRow, RunPosition};
use sx_presentation::UiStyle;
use sx_ui::draw::{FixedFonts, Look, Size, Theme};
use sx_ui::{grid_cell, Constraints, Key, Label, LayoutCx, Mods, VirtualList, Widget};

use super::grid::{Col, Grid};
use super::message::{message_grid, NAME, SIDE, TEXT, TIME};
use crate::driver::Headless;
use crate::msg::{self, Msg};
use crate::shell::Options;
use crate::view::Pictures;

fn theme() -> Theme {
    Theme::of(Look::Terminal, true)
}

fn row(text: &str, run: RunPosition, show_time: bool) -> MessageRow {
    MessageRow {
        id: MessageId(1),
        mine: false,
        author: "anna".to_owned(),
        run,
        show_time,
        member: true,
        avatar: None,
        sender: Some("anna".to_owned()),
        time: "13:04".to_owned(),
        event: false,
        text: FormattedText::plain(text),
        link: None,
        report: None,
        quote: None,
        file: None,
        reactions: Vec::new(),
        delivery: DeliveryMark::None,
        edited: false,
        deleted: None,
        forwarded: false,
        timed: None,
        mentions_me: false,
        unread: false,
        revealed: false,
        selected: false,
        marked: false,
        found: false,
        matches: Vec::new(),
        picture: None,
        actions: Vec::new(),
        grid_name: String::new(),
        name_cells: 6,
        colour: 0,
    }
}

/// The grid laid out `width` physical pixels wide, and the cell.
fn laid(mut grid: Grid, width: i32) -> (Grid, f32) {
    let (fonts, theme) = (FixedFonts, theme());
    let mut cx = LayoutCx { fonts: &fonts, theme: &theme };
    grid.layout(&mut cx, Constraints::loose(Size::new(width, 100_000)));
    let cell = grid_cell(&fonts, &theme);
    (grid, cell)
}

fn x_of(cells: u16, cell: f32) -> i32 {
    (f32::from(cells) * cell).round() as i32
}

fn line_height() -> i32 {
    let (fonts, theme) = (FixedFonts, theme());
    let mut cx = LayoutCx { fonts: &fonts, theme: &theme };
    Widget::<Msg>::layout(&mut Label::new("0"), &mut cx, Constraints::loose(Size::new(1000, 1000))).h
}

#[test]
fn the_columns_start_on_whole_cells() {
    let (grid, cell) = laid(message_grid(&row("hello", RunPosition::First, true), &Pictures::default()), 1200);
    let spans = grid.spans();
    let time = SIDE;
    let name = time + TIME + 1;
    let rule = name + NAME + 1;
    let text = rule + 1;
    assert_eq!(spans[0], Some((time, TIME)));
    assert_eq!(spans[1], Some((name, NAME)));
    assert_eq!(spans[2].map(|span| span.0), Some(rule), "the rule is on the cell after the name's gap");
    assert_eq!(spans[3].map(|span| span.0), Some(text));
    assert_eq!(grid.child(0).unwrap().base().rect.x, x_of(time, cell));
    assert_eq!(grid.child(3).unwrap().base().rect.x, x_of(text, cell));
}

#[test]
fn the_name_is_right_aligned_in_its_six_cells() {
    let (grid, cell) = laid(message_grid(&row("hi", RunPosition::First, true), &Pictures::default()), 1200);
    let name = grid.child(1).unwrap().base().rect;
    // "anna": 4 cells, ending where the 6 end.
    assert_eq!(name.x, x_of(SIDE + TIME + 1 + NAME - 4, cell));
}

#[test]
fn long_text_wraps_under_the_text_column_capped_at_84_cells() {
    let long = "word ".repeat(200);
    let (grid, cell) = laid(message_grid(&row(&long, RunPosition::First, true), &Pictures::default()), 4000);
    assert_eq!(grid.spans()[3].map(|span| span.1), Some(TEXT), "capped at 84 cells on a wide pane");
    let text = grid.child(3).unwrap().base().rect;
    assert_eq!(text.x, x_of(SIDE + TIME + 1 + NAME + 2, cell), "every line starts at the text column");
    assert!(text.w <= x_of(TEXT, cell) + 1);
    assert!(text.h >= 10 * line_height(), "wrapped onto many lines");
}

#[test]
fn a_wide_character_takes_two_cells() {
    let (grid, _) = laid(Grid::new().col(Col::Fit, Label::new("日本語")).col(Col::Fit, Label::new("ab")), 1000);
    assert_eq!(grid.spans(), vec![Some((0, 6)), Some((7, 2))]);
}

#[test]
fn a_runs_later_rows_leave_time_and_name_blank() {
    let (grid, _) = laid(message_grid(&row("more", RunPosition::Middle, false), &Pictures::default()), 1200);
    assert!(grid.child(0).is_none() && grid.child(1).is_none(), "blank time and name");
    // The time comes back where it changed.
    let (grid, _) = laid(message_grid(&row("later", RunPosition::Middle, true), &Pictures::default()), 1200);
    assert!(grid.child(0).is_some() && grid.child(1).is_none());
}

#[test]
fn optional_columns_go_when_the_line_is_too_narrow() {
    let line = || Grid::new().col(Col::Fit, Label::new("unread 2")).col(Col::Fill(None), Label::new("")).optional(Label::new("ctrl+k find"));
    let (wide, cell) = laid(line(), 1000);
    assert!(wide.spans()[2].is_some());
    let (narrow, _) = laid(line(), (14.0 * cell) as i32);
    assert!(narrow.spans()[2].is_none());
}

#[test]
fn messages_are_real_rows_for_read_as_shown() {
    let app = App::new(FakeBackend::seeded().ports());
    let options = Options { divider: 320.0, style: Some(UiStyle::Minimal), ..Options::default() };
    let mut h = Headless::new(Arc::clone(&app), options, (1130, 600), theme(), Rc::new(FixedFonts));
    let deadline = Instant::now() + Duration::from_secs(5);
    // Alt+1 opens the first chat.
    loop {
        h.idle();
        if h.shell.presenter().screen() == sx_presentation::Screen::Main {
            h.key(Key::Char('1'), Mods { alt: true, ..Mods::NONE });
        }
        h.idle();
        if h.shell.presenter().conversation().is_some_and(|c| !c.rows.is_empty()) {
            break;
        }
        assert!(Instant::now() < deadline, "no chat opened");
        std::thread::sleep(Duration::from_millis(2));
    }
    h.idle();
    h.harness.ui.layout_now();
    let visible = h.harness.ui.read::<VirtualList<Msg>, _>(msg::MESSAGES, |list| list.visible_rows()).expect("the list");
    assert!(!visible.is_empty(), "rows are shown and reported");
    app.shutdown();
}
