//! Headless tests of the minimal style's grid: columns on whole cells,
//! the name right-aligned in its six, wrapping under the text column
//! only, the 84-cell cap, wide characters on two cells, blank time and
//! name in a run, and real rows for read-as-shown.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::FakeBackend;
use caute_application::App;
use caute_domain::{FormattedText, MessageId};
use caute_presentation::conversation::{DeliveryMark, MessageRow, RunPosition};
use caute_presentation::UiStyle;
use caute_ui::draw::{FixedFonts, Look, Size, Theme};
use caute_ui::{grid_cell, Constraints, Key, Label, LayoutCx, Mods, VirtualList, Widget};

use super::grid::{Col, Grid};
use super::message::{message_grid, SIDE, TEXT, TIME};
use caute_presentation::keymode::ActionWords;

const NAME: u16 = 6;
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
        grid_name: "anna".to_owned(),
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
    let (grid, cell) = laid(message_grid(&row("hello", RunPosition::First, true), &Pictures::default(), ActionWords::default()), 1200);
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
    let (grid, cell) = laid(message_grid(&row("hi", RunPosition::First, true), &Pictures::default(), ActionWords::default()), 1200);
    let name = grid.child(1).unwrap().base().rect;
    // "anna": 4 cells, ending where the 6 end.
    assert_eq!(name.x, x_of(SIDE + TIME + 1 + NAME - 4, cell));
}

#[test]
fn long_text_wraps_under_the_text_column_capped_at_84_cells() {
    let long = "word ".repeat(200);
    let (grid, cell) = laid(message_grid(&row(&long, RunPosition::First, true), &Pictures::default(), ActionWords::default()), 4000);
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
    let (grid, _) = laid(message_grid(&row("more", RunPosition::Middle, false), &Pictures::default(), ActionWords::default()), 1200);
    assert!(grid.child(0).is_none() && grid.child(1).is_none(), "blank time and name");
    // The time comes back where it changed.
    let (grid, _) = laid(message_grid(&row("later", RunPosition::Middle, true), &Pictures::default(), ActionWords::default()), 1200);
    assert!(grid.child(0).is_some() && grid.child(1).is_none());
}

#[test]
fn optional_columns_go_when_the_line_is_too_narrow() {
    let line = || Grid::new().col(Col::Fit, Label::new("unread 2")).col(Col::Fill(None), Label::new("")).optional_at(1, Label::new("ctrl+k find"));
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
        if h.shell.presenter().screen() == caute_presentation::Screen::Main {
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

// ------------------------------------------------- the updated design, driven

use caute_domain::{ChatRef, GroupId};
use caute_presentation::{AppearanceIntent, Context, Intent, KeyMode, Screen};
use caute_ui::draw::Rect;

/// The demo data (the design's "Reading group", "Ethics") in the minimal
/// style, unlocked, `size` pixels, with the given colours and keys.
struct Demo {
    backend: FakeBackend,
    app: Arc<App>,
    h: Headless,
}

impl Drop for Demo {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

const READING: ChatRef = ChatRef::Group(GroupId(77));
const ETHICS: ChatRef = ChatRef::Group(GroupId(78));

fn demo(size: (i32, i32), dark: bool, keys: KeyMode) -> Demo {
    let backend = FakeBackend::demo();
    let app = App::new(backend.ports());
    let options = Options { divider: 320.0, style: Some(UiStyle::Minimal), keys: Some(keys), dark, ..Options::default() };
    let mut h = Headless::new(Arc::clone(&app), options, size, Theme::of(Look::Terminal, dark), Rc::new(FixedFonts));
    until(&mut h, |h| matches!(h.shell.presenter().screen(), Screen::Unlock(_) | Screen::Main));
    if h.shell.presenter().screen() != Screen::Main {
        h.type_text("demo");
        h.key(Key::Enter, Mods::NONE);
    }
    until(&mut h, |h| h.shell.presenter().screen() == Screen::Main && !h.shell.presenter().chat_list().rows.is_empty());
    Demo { backend, app, h }
}

fn until(h: &mut Headless, what: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.idle();
        if what(h) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out; modals {:?}", h.shell.presenter().modals());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn find(h: &mut Headless, text: &str) -> Option<Rect> {
    h.idle();
    h.harness.ui.find_text(text)
}

fn click_text(h: &mut Headless, text: &str) {
    let rect = find(h, text).unwrap_or_else(|| panic!("{text:?} is not on screen"));
    h.click(rect.x + rect.w / 2, rect.y + rect.h / 2);
    h.idle();
}

fn intent(h: &mut Headless, intent: Intent) {
    h.shell.message(Msg::Do(intent), &mut h.harness.ui);
    h.idle();
}

fn open(h: &mut Headless, title: &str, chat: ChatRef) {
    click_text(h, title);
    until(h, |h| h.shell.presenter().conversation().is_some_and(|c| c.chat == chat && !c.rows.is_empty()));
}

#[test]
fn the_reading_group_is_drawn_as_the_design_has_it_in_both_themes_and_key_modes() {
    for (dark, keys) in [(true, KeyMode::Standard), (false, KeyMode::Vim)] {
        let mut d = demo((1130, 680), dark, keys);
        let h = &mut d.h;
        open(h, "Reading group", READING);
        let vim = keys == KeyMode::Vim;
        // 1: names cut in the middle, both ends visible, right-aligned in one column.
        let pavlovsky = find(h, "alexande…vlovsky").expect("the first long name, cut");
        let petrovsky = find(h, "alexande…trovsky").expect("the second long name, cut");
        assert_eq!(pavlovsky.x + pavlovsky.w, petrovsky.x + petrovsky.w, "right-aligned in the name column");
        assert!(find(h, "alexander-petrovsky:").is_some(), "the preview keeps the full name");
        // 2, 3: the list's preview line, filters and new.
        assert!(find(h, "all").is_some() && find(h, "contacts").is_some() && find(h, "notes").is_some());
        assert!(find(h, if vim { "[n]ew" } else { "[+ new]" }).is_some());
        assert!(find(h, "#").is_some());
        // 6: the prompt ends with attach and send (vim NORMAL shows its keys instead).
        if vim {
            assert!(find(h, "i write · / search").is_some() || h.shell.presenter().context() == Context::Composer);
        } else {
            assert!(find(h, "[+ attach]").is_some() && find(h, "[send ↵]").is_some());
            assert!(find(h, "@reading-group >").is_some(), "the prompt names user and chat");
        }
        // 7: the new rule.
        assert!(find(h, "2 new").is_some());
        // 4: file actions in the key mode's words; the one to fetch is offered.
        assert!(find(h, if vim { "[g]et" } else { "[get]" }).is_some());
        assert!(find(h, if vim { "[o]pen" } else { "[open]" }).is_some());
        assert!(find(h, "re anna:").is_some(), "11: a quote is `re name:`");
        // 10: the status line.
        assert!(find(h, "srv ").is_some() && find(h, "unread ").is_some() && find(h, "std·vim").is_some());
        assert_eq!(find(h, "NORMAL").is_some() || find(h, "INSERT").is_some(), vim, "the mode label only with vim keys");
        h.harness.render();
    }
}

#[test]
fn the_current_message_has_the_band_and_its_author_in_full_in_the_status_line() {
    let mut d = demo((1130, 680), false, KeyMode::Vim);
    let h = &mut d.h;
    open(h, "Reading group", READING);
    h.key(Key::Escape, Mods::NONE);
    h.idle();
    h.key(Key::Char('G'), Mods::NONE);
    h.idle();
    let view = h.shell.presenter().conversation().unwrap();
    let index = view.selected.expect("a current message");
    let caute_presentation::conversation::Row::Message(row) = &view.rows[index] else { panic!("a message") };
    assert_eq!(row.author, "alexander-petrovsky");
    assert_eq!(h.shell.presenter().status_line().author.as_deref(), Some("alexander-petrovsky"));
    assert!(find(h, "alexander-petrovsky").is_some(), "the full name is on screen");
    // The band: the row of the current message is painted in the band colour.
    h.harness.render();
    let name = find(h, "alexande…trovsky").unwrap();
    let theme = h.harness.ui.theme().clone();
    let pixel = h.harness.pixel(name.x - 4, name.y + 1);
    assert_eq!(pixel, theme.band.to_pixel(), "the current message lies on the band");
    // `g` gets its file: keys act on the current message only.
    h.key(Key::Char('g'), Mods::NONE);
    h.key(Key::Char('G'), Mods::NONE);
    h.idle();
    until(h, |h| {
        let view = h.shell.presenter().conversation().unwrap();
        view.rows.iter().any(|r| matches!(r, caute_presentation::conversation::Row::Message(m) if m.author == "alexander-petrovsky" && m.file.as_ref().is_some_and(|f| !f.actions.contains(&caute_presentation::MessageAction::ReceiveFile))))
    });
    let mira_still_offered = h.shell.presenter().conversation().unwrap().rows.iter().any(|r| {
        matches!(r, caute_presentation::conversation::Row::Message(m) if m.author == "mira" && m.file.as_ref().is_some_and(|f| f.actions.contains(&caute_presentation::MessageAction::ReceiveFile)))
    });
    assert!(mira_still_offered, "the other file is untouched");
}

#[test]
fn clicks_on_get_attach_send_filters_and_new_do_what_they_say() {
    let mut d = demo((1130, 680), true, KeyMode::Standard);
    let h = &mut d.h;
    // Filters.
    click_text(h, "groups");
    until(h, |h| h.shell.presenter().chat_list().filters.iter().any(|f| f.label == "groups" && f.active));
    assert!(h.shell.presenter().chat_list().rows.iter().all(|row| row.prefix == '#'));
    click_text(h, "all");
    until(h, |h| h.shell.presenter().chat_list().filters[0].active);
    // New.
    click_text(h, "[+ new]");
    until(h, |h| !h.shell.presenter().modals().is_empty());
    h.key(Key::Escape, Mods::NONE);
    until(h, |h| h.shell.presenter().modals().is_empty());
    // Get: the newest file of the reading group.
    open(h, "Reading group", READING);
    let get = find(h, "[get]").unwrap();
    let last = {
        // The lowest [get] on screen is the newest file.
        let mut at = get;
        for y in (get.y + 1..h.harness.ui.size().h).step_by(4) {
            if let Some(found) = h.harness.ui.find_text("[get]").filter(|r| r.y > at.y && r.y <= y) {
                at = found;
            }
        }
        at
    };
    h.click(last.x + last.w / 2, last.y + last.h / 2);
    h.idle();
    until(h, |h| {
        h.shell.presenter().conversation().unwrap().rows.iter().filter(|r| matches!(r, caute_presentation::conversation::Row::Message(m) if m.file.as_ref().is_some_and(|f| f.actions.contains(&caute_presentation::MessageAction::ReceiveFile)))).count() < 2
    });
    // Attach.
    click_text(h, "[+ attach]");
    until(h, |h| !h.shell.presenter().modals().is_empty());
    h.key(Key::Escape, Mods::NONE);
    until(h, |h| h.shell.presenter().modals().is_empty());
    // Send.
    h.shell.message(Msg::FieldPressed(crate::msg::FieldId::Composer), &mut h.harness.ui);
    h.type_text("sent by a click");
    h.idle();
    click_text(h, "[send ↵]");
    until(h, |h| h.shell.presenter().conversation().unwrap().rows.iter().any(|r| matches!(r, caute_presentation::conversation::Row::Message(m) if m.text.to_plain() == "sent by a click")));
}

#[test]
fn a_failed_message_shows_a_warning_mark_and_retry_sends_it_again() {
    let mut d = demo((1130, 680), true, KeyMode::Standard);
    let h = &mut d.h;
    open(h, "Ethics", ETHICS);
    let mark = find(h, "[retry]").expect("a failed message offers [retry]");
    // The `!` before it in the warning colour.
    h.harness.render();
    let warn = h.harness.ui.theme().danger.to_pixel();
    let painted = (mark.x - 30..mark.x).any(|x| (mark.y..mark.y + mark.h).any(|y| h.harness.pixel(x, y) == warn));
    assert!(painted, "`!` is in the warning colour");
    click_text(h, "[retry]");
    until(h, |h| find_none(h, "[retry]"));
    let texts: Vec<_> = d.backend.messages(ETHICS).iter().map(|m| (m.text.to_plain(), matches!(m.delivery, caute_domain::Delivery::Failed(_)))).collect();
    assert_eq!(texts.iter().filter(|(text, _)| text == "Could we move the seminar to Thursday?").count(), 1, "{texts:?}");
    assert!(!texts.iter().any(|(_, failed)| *failed), "{texts:?}");
}

fn find_none(h: &Headless, text: &str) -> bool {
    // `find` needs a mutable layout; the presenter tells the same.
    let _ = text;
    h.shell.presenter().conversation().is_some_and(|c| {
        !c.rows.iter().any(|r| matches!(r, caute_presentation::conversation::Row::Message(m) if m.delivery.failed()))
    })
}

#[test]
fn a_narrow_window_drops_the_hints_first_and_never_the_clock() {
    let mut d = demo((520, 700), true, KeyMode::Standard);
    let h = &mut d.h;
    open(h, "Reading group", READING);
    let clock = h.shell.presenter().status_line().clock;
    let at = find(h, &clock).expect("the clock is shown");
    assert!(at.x + at.w <= 520, "the clock is whole: {at:?}");
    assert!(find(h, "ctrl+k find").is_none(), "the hints gave way");
    assert!(find(h, "std·vim").is_some(), "the key switch fits without them");
    // Narrower still: the key switch goes too, the clock stays.
    h.harness.ui.resize(caute_ui::draw::Size::new(260, 700));
    h.idle();
    let at = find(h, &clock).expect("the clock is still shown");
    assert!(at.x + at.w <= 260, "{at:?}");
    assert!(find(h, "std·vim").is_none());
    // Wide: the hints come back.
    h.harness.ui.resize(caute_ui::draw::Size::new(1300, 700));
    assert!(find(h, "ctrl+k find").is_some());
}

#[test]
fn style_and_key_mode_switch_at_run_time_and_the_switch_is_clickable() {
    let mut d = demo((1130, 680), false, KeyMode::Standard);
    let h = &mut d.h;
    open(h, "Reading group", READING);
    assert!(find(h, "[+ new]").is_some());
    click_text(h, "std·vim");
    until(h, |h| h.shell.presenter().appearance().keys == KeyMode::Vim);
    assert!(find(h, "[n]ew").is_some() && find(h, "[g]et").is_some(), "rows and buttons in the vim manner");
    assert!(find(h, "NORMAL").is_some() || find(h, "INSERT").is_some());
    click_text(h, "std·vim");
    until(h, |h| h.shell.presenter().appearance().keys == KeyMode::Standard);
    assert!(find(h, "NORMAL").is_none() && find(h, "INSERT").is_none());
    for style in [UiStyle::Normal, UiStyle::Minimal] {
        intent(h, Intent::Appearance(AppearanceIntent::SetStyle(style)));
        assert_eq!(find(h, "[+ attach]").is_some(), style == UiStyle::Minimal, "{style:?}");
        assert_eq!(h.shell.presenter().conversation().map(|c| c.chat), Some(READING));
    }
    intent(h, Intent::Appearance(AppearanceIntent::ToggleTheme));
    assert!(h.harness.ui.theme().dark);
    assert!(find(h, "alexande…trovsky").is_some());
}

#[test]
fn all_after_unread_shows_the_whole_list_again() {
    let mut d = demo((1130, 680), true, KeyMode::Standard);
    let h = &mut d.h;
    let total = h.shell.presenter().chat_list().rows.len();
    click_text(h, "all");
    click_text(h, "unread");
    click_text(h, "all");
    h.harness.render();
    assert_eq!(h.shell.presenter().chat_list().rows.len(), total);
    let rows = h.shell.presenter().chat_list().rows;
    let list = h.harness.ui.read::<VirtualList<Msg>, _>(msg::CHAT_LIST, |l| Widget::<Msg>::base(l).rect).unwrap();
    for row in rows.iter().take(9) {
        let at = find(h, &row.title).unwrap_or_else(|| panic!("{} not drawn", row.title));
        assert!(at.y >= list.y && at.y < list.bottom(), "{} drawn outside the list", row.title);
    }
    let mut ys: Vec<i32> = rows.iter().take(9).map(|r| find(h, &r.title).unwrap().y).collect();
    let sorted = { let mut v = ys.clone(); v.sort(); v };
    assert_eq!(ys, sorted, "in order");
    ys.dedup();
    assert_eq!(ys.len(), 9, "one row each");
}

#[test]
fn all_after_unread_from_a_scrolled_list_and_an_opened_chat() {
    for size in [(1130, 680), (1130, 400), (1130, 330), (520, 400)] {
        let mut d = demo(size, true, KeyMode::Standard);
        let h = &mut d.h;
        let total = h.shell.presenter().chat_list().rows.len();
        let list = h.harness.ui.read::<VirtualList<Msg>, _>(msg::CHAT_LIST, |l| Widget::<Msg>::base(l).rect).unwrap();
        h.wheel(list.x + 20, list.y + 20, 20.0);
        h.idle();
        click_text(h, "unread");
        let unread: Vec<_> = h.shell.presenter().chat_list().rows.iter().map(|r| r.title.clone()).collect();
        // Open one: it is read as shown, and stays in the unread list.
        // The lowest unread chat on screen.
        // (One pane in a narrow window: opening a chat would hide the list.)
        if let Some(name) = unread.iter().rev().filter(|_| size.0 > 600).find(|name| find(h, name).is_some_and(|at| at.y < list.bottom())).cloned() {
            click_text(h, &name);
        }
        let after_unread = h.harness.ui.read::<VirtualList<Msg>, _>(msg::CHAT_LIST, |l| (l.len(), l.visible_rows())).unwrap();
        click_text(h, "all");
        h.harness.render();
        let (len, visible) = h.harness.ui.read::<VirtualList<Msg>, _>(msg::CHAT_LIST, |l| (l.len(), l.visible_rows())).unwrap();
        let rows = h.shell.presenter().chat_list().rows;
        assert_eq!((rows.len(), len), (total, total), "{size:?}");
        let _ = after_unread;
        assert_eq!(visible.start, 0, "{size:?}: the whole list shows from its top, not scrolled to the chat opened under unread");
        let first = &rows[visible.start].title;
        assert!(find(h, first).is_some(), "{size:?}: {first} not drawn");
    }
}
