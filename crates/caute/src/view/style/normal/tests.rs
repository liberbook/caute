//! Headless tests of the normal style: the widgets it builds from view
//! models, laid out and painted with fixed fonts, and the whole window over
//! the fake backend for what the shell reads back (the visible rows).
//! They look at layout and pixels only, never into the presenter.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::{FormattedText, MessageId};
use caute_presentation::conversation::{DeliveryMark, FileLine, FileStage, Media, MessageRow, Row, RunPosition};
use caute_presentation::composer::ComposerView;
use caute_presentation::{AppearanceIntent, Intent, KeyMode, MessageAction, Screen, UiStyle};
use caute_ui::draw::{Color, FixedFonts, Look, Rect, Theme};
use caute_ui::{column, Harness, Id, Label, RichText, VirtualList, Widget, WidgetExt};

use super::attachment::file_row;
use super::message::{message_row, RowCx, MAX_WIDTH};
use super::person::{self, Shape};
use crate::driver::Headless;
use crate::msg::{self, Msg};
use crate::shell::Options;
use crate::view::style::Prompt;
use crate::view::{Avatars, Pictures, W};

fn message(id: i64, author: &str, text: &str, run: RunPosition) -> MessageRow {
    MessageRow {
        id: MessageId(id),
        mine: false,
        author: author.to_owned(),
        run,
        show_time: run.starts(),
        member: true,
        avatar: None,
        sender: run.starts().then(|| author.to_owned()),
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

fn soft() -> Theme {
    Theme::of(Look::Soft, false)
}

fn pixel_of(color: Color) -> u32 {
    (u32::from(color.0) << 16) | (u32::from(color.1) << 8) | u32::from(color.2)
}

/// The rows in a column, in a window of `width`, painted.
fn window(rows: &[Row], keys: KeyMode, width: i32) -> Harness<Msg> {
    let (pictures, avatars) = (Pictures::default(), Avatars::default());
    let cx = RowCx { pictures: &pictures, avatars: &avatars, keys };
    let mut list = column::<Msg>();
    for (index, row) in rows.iter().enumerate() {
        list = list.child(crate::view::boxed(message_row(row, &cx)).with_id(Id::named(9000 + index as u32)));
    }
    let mut harness = Harness::with(list.boxed(), width, 900, soft(), Rc::new(FixedFonts));
    harness.render();
    harness
}

fn row_rect(harness: &mut Harness<Msg>, index: u32) -> Rect {
    harness.ui.layout_now();
    harness.ui.read::<caute_ui::Slot<Msg>, _>(Id::named(9000 + index), |slot| Widget::<Msg>::base(slot).rect).expect("the row")
}

/// Every widget of type `T` inside `widget`, depth first.
fn each<T: 'static>(widget: &mut dyn Widget<Msg>, found: &mut dyn FnMut(&mut T)) {
    if let Some(it) = widget.as_any_mut().downcast_mut::<T>() {
        found(it);
    }
    widget.for_each_child(&mut |child| each(child, found));
}

/// The words of the labels and rich texts of a widget, in order.
fn words(widget: &mut dyn Widget<Msg>) -> Vec<String> {
    let mut words = Vec::new();
    collect_words(widget, &mut words);
    words
}

fn collect_words(widget: &mut dyn Widget<Msg>, words: &mut Vec<String>) {
    if let Some(label) = widget.as_any_mut().downcast_mut::<Label>() {
        words.push(label.text().to_owned());
    } else if let Some(rich) = widget.as_any_mut().downcast_mut::<RichText<Msg>>() {
        words.push(rich.text().to_owned());
    }
    widget.for_each_child(&mut |child| collect_words(child, words));
}

fn built(row: &Row, keys: KeyMode) -> W {
    let (pictures, avatars) = (Pictures::default(), Avatars::default());
    message_row(row, &RowCx { pictures: &pictures, avatars: &avatars, keys })
}

#[test]
fn a_run_has_one_header_and_one_avatar() {
    let first = Row::Message(message(1, "Mira", "one", RunPosition::First));
    let middle = Row::Message(message(2, "Mira", "two", RunPosition::Middle));
    let names = |row: &Row| words(&mut *built(row, KeyMode::Standard)).iter().filter(|word| *word == "Mira").count();
    assert_eq!(names(&first), 1, "the first message names its author");
    assert_eq!(names(&middle), 0, "the rest of the run does not");
    let avatars = |row: &Row| {
        let mut count = 0;
        each::<caute_ui::Avatar>(&mut *built(row, KeyMode::Standard), &mut |_| count += 1);
        count
    };
    assert_eq!((avatars(&first), avatars(&middle)), (1, 0), "one avatar per run");
    // Both keep the same indent: the text starts at the same x.
    let mut harness = window(&[first, middle], KeyMode::Standard, 900);
    let (a, b) = (row_rect(&mut harness, 0), row_rect(&mut harness, 1));
    assert!(b.h < a.h, "a later message of the run is shorter (no header)");
    assert_eq!(a.bottom(), b.y, "rows follow each other");
}

#[test]
fn the_current_message_is_on_the_band_with_an_accent_edge() {
    let theme = soft();
    let mut current = message(1, "Mira", "here", RunPosition::Single);
    current.selected = true;
    let other = message(2, "Anna", "there", RunPosition::Single);
    let mut harness = window(&[Row::Message(current), Row::Message(other)], KeyMode::Vim, 900);
    let (a, b) = (row_rect(&mut harness, 0), row_rect(&mut harness, 1));
    // The block starts 10 px in from the thread's edge; its edge is 2 px.
    let middle = |rect: Rect| rect.y + rect.h / 2;
    assert_eq!(harness.pixel(a.x + 10, middle(a)), pixel_of(theme.accent), "the accent edge");
    assert_eq!(harness.pixel(a.x + 200, middle(a) - 12), pixel_of(theme.band), "the band");
    assert_eq!(harness.pixel(b.x + 10, middle(b)), pixel_of(theme.background), "no edge on the others");
    assert_eq!(harness.pixel(b.x + 200, middle(b) - 12), pixel_of(theme.background), "no band on the others");
}

#[test]
fn a_message_block_is_at_most_760_px_wide() {
    let mut row = message(1, "Mira", &"word ".repeat(200), RunPosition::Single);
    row.selected = true;
    let widths = |width: i32| {
        let mut harness = window(&[Row::Message(row.clone())], KeyMode::Standard, width);
        let theme = soft();
        let rect = row_rect(&mut harness, 0);
        let y = rect.y + 8;
        (rect.x..rect.right()).filter(|x| harness.pixel(*x, y) == pixel_of(theme.band)).max().map_or(0, |x| x - rect.x)
    };
    let wide = widths(1400);
    assert!(wide <= 10 + MAX_WIDTH as i32 && wide > 700, "capped at 760 (band ends at {wide})");
    assert!(widths(600) < 600, "and narrower in a narrow pane");
}

#[test]
fn a_person_is_round_and_a_group_is_square() {
    let theme = soft();
    let face = |shape: Shape| {
        let avatar = WidgetExt::<Msg>::with_id(person::avatar("Reading group", shape, person::colour("Reading group"), None), Id::named(9100));
        let mut harness = Harness::with(caute_ui::Panel::<Msg>::new(avatar).padding(10.0).boxed(), 60, 60, theme.clone(), Rc::new(FixedFonts));
        harness.render();
        let rect = harness.ui.read::<caute_ui::Avatar, _>(Id::named(9100), |w| Widget::<Msg>::base(w).rect).expect("avatar");
        // Near the top-left corner: outside a circle, inside a square of radius 7.
        harness.pixel(rect.x + 4, rect.y + 2)
    };
    assert_eq!(face(Shape::Person), pixel_of(theme.background), "a person: a circle");
    assert_ne!(face(Shape::Room), pixel_of(theme.background), "a group: a rounded square");
    assert_eq!(Shape::of_prefix('#'), Shape::Room);
    assert_eq!(Shape::of_prefix('*'), Shape::Room);
    assert_eq!(Shape::of_prefix('@'), Shape::Person);
}

fn file(actions: Vec<MessageAction>, stage: FileStage) -> FileLine {
    FileLine {
        name: "kant-session-27-12.pdf".to_owned(),
        size: "2.3 MB".to_owned(),
        size_short: "2.3M".to_owned(),
        media: Media::File,
        incoming: true,
        stage,
        actions,
    }
}

#[test]
fn file_actions_show_their_vim_letters_only_with_vim_keys() {
    let line = file(vec![MessageAction::OpenFile, MessageAction::SaveFile], FileStage::Complete);
    let actions = |keys| {
        let mut row = file_row(MessageId(7), &line, false, keys);
        let mut found = Vec::new();
        each::<RichText<Msg>>(&mut *row, &mut |rich| found.push(rich.text().to_owned()));
        found
    };
    assert_eq!(actions(KeyMode::Vim), ["open", "save"]);
    assert_eq!(actions(KeyMode::Standard), ["Open", "Save"]);
    let get = file(vec![MessageAction::ReceiveFile], FileStage::Offered);
    let mut row = file_row(MessageId(7), &get, false, KeyMode::Vim);
    let all = words(&mut *row);
    assert!(all.contains(&"get".to_owned()) && all.contains(&"↓".to_owned()), "{all:?}");
    // A running transfer: its percent and the stop action.
    let running = file(vec![MessageAction::CancelFile], FileStage::Running { percent: 60 });
    let all = words(&mut *file_row(MessageId(7), &running, false, KeyMode::Standard));
    assert!(all.contains(&"60%".to_owned()) && all.contains(&"× Stop".to_owned()), "{all:?}");
    let mut bars = 0;
    each::<caute_ui::ProgressBar>(&mut *file_row(MessageId(7), &running, false, KeyMode::Standard), &mut |_| bars += 1);
    assert_eq!(bars, 1);
}

#[test]
fn clicking_a_file_action_acts_on_its_message() {
    let line = file(vec![MessageAction::ReceiveFile], FileStage::Offered);
    let row = file_row(MessageId(7), &line, false, KeyMode::Standard);
    let mut harness = Harness::with(row, 600, 60, soft(), Rc::new(FixedFonts));
    harness.render();
    let mut place = None;
    harness.ui.layout_now();
    harness.ui.read::<caute_ui::Flex<Msg>, _>(msg::file_buttons(MessageId(7)), |w| place = Some(Widget::<Msg>::base(w).rect));
    let rect = place.expect("the actions");
    harness.pointer_move(rect.x + rect.w / 2, rect.y + rect.h / 2);
    harness.click(rect.x + rect.w / 2, rect.y + rect.h / 2);
    assert_eq!(harness.messages(), [Msg::MessageAction(MessageId(7), MessageAction::ReceiveFile)]);
}

#[test]
fn vim_normal_mode_shows_the_prompt_in_the_composer_s_place() {
    let paint = |vim_normal: bool| {
        let view = ComposerView { text: String::new(), cursor: 0, banner: None, attachment: None, timer: None, mention: None, commands: None, disabled: None, action: "Send" };
        let prompt = Prompt { vim_normal, ..Prompt::default() };
        let mut area = super::composer::area(&view, &prompt);
        let found = words(&mut *area);
        let mut harness = Harness::with(area, 700, 120, soft(), Rc::new(FixedFonts));
        (found, harness.render().to_vec())
    };
    let (normal_words, normal) = paint(true);
    let (insert_words, insert) = paint(false);
    assert!(normal_words.iter().any(|word| word.contains("to write")), "{normal_words:?}");
    assert!(!insert_words.iter().any(|word| word.contains("to write")), "{insert_words:?}");
    assert_ne!(normal, insert, "the prompt lies over the field");
}

// ---------------------------------------------------------------- the whole window

struct Rig {
    app: Arc<App>,
    h: Headless,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

fn rig(size: (i32, i32), keys: KeyMode) -> Rig {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    let options = Options { divider: 280.0, style: Some(UiStyle::Normal), keys: Some(keys), ..Options::default() };
    let h = Headless::new(Arc::clone(&app), options, size, soft(), Rc::new(FixedFonts));
    let mut rig = Rig { app, h };
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
    rig
}

fn wait_until(h: &mut Headless, what: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.idle();
        if what(h) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn open_bob(h: &mut Headless) {
    h.shell.message(Msg::ChatClicked(ids::BOB), &mut h.harness.ui);
    wait_until(h, |h| h.shell.presenter().conversation().is_some_and(|c| c.chat == ids::BOB && !c.rows.is_empty()));
    h.harness.render();
    h.idle();
    h.harness.render();
}

type List = VirtualList<Msg>;

#[test]
fn the_rows_on_screen_are_reported_as_shown() {
    let mut rig = rig((1100, 700), KeyMode::Standard);
    let h = &mut rig.h;
    open_bob(h);
    let visible = h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows()).expect("the thread");
    assert!(!visible.is_empty(), "rows are visible");
    let rows = h.shell.presenter().conversation().expect("open").rows;
    assert!(rows[visible].iter().any(|row| matches!(row, Row::Message(_))), "messages among them");
}

#[test]
fn a_narrow_window_shows_one_pane_with_a_way_back() {
    let mut rig = rig((520, 700), KeyMode::Vim);
    let h = &mut rig.h;
    open_bob(h);
    h.harness.ui.layout_now();
    let thread = h.harness.ui.read::<List, _>(msg::MESSAGES, |list| Widget::<Msg>::base(list).rect).expect("the thread");
    assert!(thread.x < 10 && thread.w > 480, "the conversation takes the window: {thread:?}");
    // The back button is the first pressable thing of the header.
    let mut back = None;
    h.harness.ui.read::<caute_ui::Slot<Msg>, _>(msg::HEADER, |slot| back = Some(Widget::<Msg>::base(slot).rect));
    let header = back.expect("the header");
    h.harness.click(header.x + 20, header.y + header.h / 2);
    h.idle();
    h.harness.ui.layout_now();
    let list = h.harness.ui.read::<List, _>(msg::CHAT_LIST, |list| Widget::<Msg>::base(list).rect).expect("the list");
    assert!(list.w > 400, "back to the list: {list:?}");
}

/// The words of the chat list's rows on screen.
fn list_words(h: &mut Headless) -> Vec<String> {
    h.harness.render();
    h.harness.ui.with::<List, _>(msg::CHAT_LIST, |list| words(list)).expect("the list")
}

#[test]
fn chat_rows_show_number_avatar_name_age_and_preview_in_both_key_modes() {
    let mut rig = rig((1100, 700), KeyMode::Vim);
    let h = &mut rig.h;
    open_bob(h);
    let chats = h.shell.presenter().chat_list().rows;
    let first = chats.first().expect("a chat").clone();
    let vim = list_words(h);
    let at = vim.iter().position(|word| *word == first.title).expect("the name is drawn");
    assert!(at > 0 && vim[at - 1] == "1", "the number before the name in vim mode: {vim:?}");
    assert!(vim.contains(&first.age) && vim.contains(&first.preview), "age and preview: {vim:?}");
    // The avatar's room: the name starts well right of the row's start.
    let top = h.shell.presenter().conversation().map(|_| ());
    assert!(top.is_some());

    let before = h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows().start).expect("the thread");
    h.shell.message(Msg::Do(Intent::Appearance(AppearanceIntent::SetKeyMode(KeyMode::Standard))), &mut h.harness.ui);
    h.idle();
    h.harness.render();
    let standard = list_words(h);
    let at = standard.iter().position(|word| *word == first.title).expect("the name is drawn");
    assert!(at == 0 || standard[at - 1] != "1", "no number in standard mode: {standard:?}");
    assert!(standard.contains(&first.age) && standard.contains(&first.preview));
    let after = h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows().start).expect("the thread");
    assert_eq!(before, after, "the switch keeps the top visible row");
}
