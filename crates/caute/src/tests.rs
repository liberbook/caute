//! The window front end driven headlessly: real key, pointer and wheel
//! events go through the shell over the in-memory backend, and the tests
//! look at the view models, the widgets and the painted pixels.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::ChatRef;
use caute_presentation::conversation::Row;
use caute_presentation::modal::{Modal, SheetLine};
use caute_presentation::{Context, Focus, Screen, UnlockStage};
use caute_ui::draw::{FixedFonts, Rect, Theme};
use caute_ui::{Key, Mods, Pressable, Slot, VirtualList, Widget};

use crate::driver::Headless;
use crate::msg::{self, LayerIds, Msg};
use crate::shell::Options;

type List = VirtualList<Msg>;
type Field = caute_ui::TextInput<Msg>;

/// The shell over the fake backend; the application stops when it is dropped.
struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    h: Headless,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

fn rig_with(backend: FakeBackend) -> Rig {
    let app = App::new(backend.ports());
    let options = Options {
        divider: 320.0,
        style: Some(caute_presentation::UiStyle::Normal),
        ..Options::default()
    };
    let h = Headless::new(
        Arc::clone(&app),
        options,
        (1000, 700),
        Theme::light(),
        Rc::new(FixedFonts),
    );
    Rig { backend, app, h }
}

/// The seeded data on the main screen (it has no passphrase).
fn rig() -> Rig {
    let mut rig = rig_with(FakeBackend::seeded());
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
    rig
}

/// Lets the application work until `what` holds; some events come through
/// its event-pump thread, so one `idle` is not always enough.
fn wait_until(h: &mut Headless, what: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.idle();
        if what(h) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out; context {:?}, modals {:?}",
            h.shell.presenter().context(),
            h.shell.presenter().modals()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Where a widget is, after a layout.
fn rect<T: Widget<Msg> + 'static>(h: &mut Headless, id: caute_ui::Id) -> Rect {
    h.harness.ui.layout_now();
    h.harness
        .ui
        .read::<T, _>(id, |w| Widget::<Msg>::base(w).rect)
        .unwrap_or_else(|| panic!("no widget {id:?}"))
}

fn center(rect: Rect) -> (i32, i32) {
    (rect.x + rect.w / 2, rect.y + rect.h / 2)
}

fn press(h: &mut Headless, key: Key, mods: Mods) {
    h.key(key, mods);
    h.idle();
}

/// The middle of a chat's row; the list is not scrolled in these tests.
fn chat_row_center(h: &mut Headless, chat: ChatRef) -> (i32, i32) {
    let index = h
        .shell
        .presenter()
        .chat_list()
        .rows
        .iter()
        .position(|row| row.chat == chat)
        .expect("the chat is listed");
    let list = rect::<List>(h, msg::CHAT_LIST);
    let title = h.shell.presenter().chat_list().rows[index].title.clone();
    let title = h.harness.ui.find_text(&title).expect("the row is drawn");
    assert!(title.y >= list.y && title.bottom() <= list.bottom(), "the row is in view");
    center(title)
}

fn open_chat(h: &mut Headless, chat: ChatRef) {
    let (x, y) = chat_row_center(h, chat);
    h.click(x, y);
    wait_until(h, |h| {
        h.shell
            .presenter()
            .conversation()
            .is_some_and(|c| c.chat == chat && !c.rows.is_empty())
    });
}

fn field_text(h: &mut Headless, id: caute_ui::Id) -> String {
    h.harness
        .ui
        .read::<Field, _>(id, |field| field.text().to_owned())
        .expect("the field")
}

fn composer_model(h: &Headless) -> String {
    h.shell.presenter().composer().expect("a composer").text
}

fn row_count(h: &Headless) -> usize {
    h.shell
        .presenter()
        .conversation()
        .map_or(0, |c| c.rows.len())
}

fn loaded(h: &Headless) -> usize {
    h.shell
        .presenter()
        .state()
        .open
        .as_ref()
        .map_or(0, |open| open.messages.len())
}

fn messages(h: &mut Headless) -> Rect {
    rect::<List>(h, msg::MESSAGES)
}

fn at_bottom(h: &mut Headless) -> bool {
    h.harness
        .ui
        .read::<List, _>(msg::MESSAGES, List::is_at_bottom)
        .expect("the conversation")
}

/// The painted lines of the conversation list, without its scroll bar and
/// its lower right corner (where the jump button comes and goes).
fn list_pixels(h: &mut Headless) -> Vec<Vec<u32>> {
    let area = messages(h);
    h.harness.render();
    let right = |y: i32| {
        if y > area.bottom() - 90 {
            area.right() - 90
        } else {
            area.right() - 14
        }
    };
    (area.y..area.bottom())
        .map(|y| (area.x..right(y)).map(|x| h.harness.pixel(x, y)).collect())
        .collect()
}

/// Two pictures of the list are the same; says where they differ if not.
fn assert_same_picture(after: &[Vec<u32>], before: &[Vec<u32>], what: &str) {
    let differ: Vec<usize> = (0..before.len().max(after.len()))
        .filter(|y| before.get(*y) != after.get(*y))
        .collect();
    assert!(
        differ.is_empty(),
        "{what}: {} lines differ, first {:?}, last {:?}",
        differ.len(),
        differ.first(),
        differ.last()
    );
}

/// Scrolls the conversation to its end with the wheel.
fn wheel_to_bottom(h: &mut Headless) {
    let (x, y) = center(messages(h));
    for _ in 0..20 {
        if at_bottom(h) {
            break;
        }
        h.wheel(x, y, 2000.0);
        h.idle();
    }
    assert!(at_bottom(h));
}

/// Right-clicks the newest message, probing up from the bottom of the list
/// for a bubble (they are on either side).
fn open_message_menu(h: &mut Headless) {
    let area = messages(h);
    for y in (area.bottom() - 60..area.bottom() - 4).rev().step_by(4) {
        for x in [area.right() - 40, area.x + 40] {
            h.right_click(x, y);
            h.idle();
            if h.shell.presenter().context() == Context::Menu {
                return;
            }
        }
    }
    panic!("no message under the pointer near the bottom of {area:?}");
}

fn chat_open_named(h: &Headless, title: &str) -> bool {
    h.shell
        .presenter()
        .conversation()
        .is_some_and(|c| c.title == title)
}

/// Clicks the line of the top sheet whose action label starts with `label`.
fn click_sheet_line(h: &mut Headless, label: &str) {
    let modals = h.shell.presenter().modals();
    let depth = modals.len() - 1;
    let Some(Modal::Sheet(sheet)) = modals.last() else {
        panic!("expected a sheet, found {modals:?}")
    };
    let index = sheet
        .lines
        .iter()
        .position(|line| matches!(line, SheetLine::Action { label: l, .. } if l.starts_with(label)))
        .unwrap_or_else(|| panic!("no line {label:?}"));
    let (x, y) = center(rect::<Pressable<Msg>>(h, LayerIds::at(depth).line(index)));
    h.click(x, y);
    h.idle();
}

fn top_is_form(h: &Headless) -> bool {
    matches!(h.shell.presenter().modals().last(), Some(Modal::Form(_)))
}

// ---------------------------------------------------------------- unlock

#[test]
fn a_wrong_passphrase_is_refused_and_the_right_one_opens_the_chats() {
    let mut rig = rig_with(FakeBackend::seeded().with_passphrase("right"));
    let h = &mut rig.h;
    wait_until(
        h,
        |h| matches!(h.shell.presenter().screen(), Screen::Unlock(view) if view.stage == UnlockStage::Prompt),
    );
    assert_eq!(h.harness.ui.state().focus, Some(msg::PASSPHRASE));
    h.type_text("wrong");
    assert_eq!(field_text(h, msg::PASSPHRASE), "wrong");
    press(h, Key::Enter, Mods::NONE);
    wait_until(
        h,
        |h| matches!(h.shell.presenter().screen(), Screen::Unlock(view) if view.stage == UnlockStage::WrongPassphrase),
    );
    assert_eq!(
        field_text(h, msg::PASSPHRASE),
        "",
        "the wrong passphrase is cleared"
    );

    h.type_text("right");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().screen() == Screen::Main);
    assert!(!h.shell.presenter().chat_list().rows.is_empty());
}

#[test]
fn the_demo_passphrase_unlocks_the_demo_data() {
    let mut rig = rig_with(FakeBackend::demo());
    let h = &mut rig.h;
    wait_until(h, |h| {
        matches!(h.shell.presenter().screen(), Screen::Unlock(_))
    });
    h.type_text("demo");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().screen() == Screen::Main);
}

#[test]
fn data_held_by_another_program_shows_why() {
    let mut rig = rig_with(FakeBackend::seeded().held_by("SimpleX Chat"));
    wait_until(
        &mut rig.h,
        |h| matches!(h.shell.presenter().screen(), Screen::Unlock(view) if matches!(&view.stage, UnlockStage::Failed { reason } if reason.contains("SimpleX Chat"))),
    );
    assert_eq!(rig.h.shell.presenter().context(), Context::Failed);
}

#[test]
fn an_upgrade_is_asked_for_and_enter_accepts_it() {
    let mut rig = rig_with(FakeBackend::seeded().with_upgrade("m20261201_chat_relays"));
    let h = &mut rig.h;
    wait_until(
        h,
        |h| matches!(h.shell.presenter().screen(), Screen::Unlock(view) if matches!(view.stage, UnlockStage::Upgrade { .. })),
    );
    assert!(!rig.backend.is_open());
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().screen() == Screen::Main);
}

// ---------------------------------------------------------------- chats and the composer

#[test]
fn clicking_a_chat_opens_it_with_the_composer_focused_and_the_row_selected() {
    let mut rig = rig();
    let h = &mut rig.h;
    let (_, y) = chat_row_center(h, ids::CAROL);
    // Between the name and the time: only the row's own background is there.
    let list = rect::<List>(h, msg::CHAT_LIST);
    let x = list.x + list.w * 2 / 3;
    h.harness.render();
    let selection = h.harness.ui.theme().band.to_pixel();
    assert_ne!(h.harness.pixel(x, y), selection);

    open_chat(h, ids::CAROL);
    assert_eq!(h.shell.presenter().focus(), Focus::Composer);
    assert_eq!(h.harness.ui.state().focus, Some(msg::COMPOSER));
    h.harness.render();
    assert_eq!(
        h.harness.pixel(x, y),
        selection,
        "the open chat's row is painted selected"
    );
}

#[test]
fn enter_sends_the_composer_text_and_empties_it() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    let rows = row_count(h);
    h.type_text("Hello there");
    assert_eq!(composer_model(h), "Hello there");
    press(h, Key::Enter, Mods::NONE);
    // One more row, or two when it opens a new day.
    wait_until(h, |h| row_count(h) > rows);
    assert_eq!(
        rig.backend.last_text(ids::CAROL).as_deref(),
        Some("Hello there")
    );
    assert_eq!(field_text(h, msg::COMPOSER), "");
    assert_eq!(composer_model(h), "");
}

#[test]
fn the_send_button_sends_too() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    h.type_text("By button");
    let (x, y) = center(rect::<caute_ui::Button<Msg>>(h, msg::SEND));
    h.click(x, y);
    wait_until(h, |h| composer_model(h).is_empty());
    assert_eq!(
        rig.backend.last_text(ids::CAROL).as_deref(),
        Some("By button")
    );
    assert_eq!(field_text(&mut rig.h, msg::COMPOSER), "");
}

#[test]
fn shift_enter_breaks_the_line_instead_of_sending() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    let before = rig.backend.last_text(ids::CAROL);
    h.type_text("one");
    press(h, Key::Enter, Mods::SHIFT);
    h.type_text("two");
    h.idle();
    assert_eq!(field_text(h, msg::COMPOSER), "one\ntwo");
    assert_eq!(composer_model(h), "one\ntwo");
    assert_eq!(rig.backend.last_text(ids::CAROL), before);
}

#[test]
fn typing_in_the_middle_keeps_the_presenter_in_step_with_the_widget() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    h.type_text("helo");
    press(h, Key::Left, Mods::NONE);
    h.type_text("l");
    h.idle();
    assert_eq!(field_text(h, msg::COMPOSER), "hello");
    let composer = h.shell.presenter().composer().expect("a composer");
    assert_eq!((composer.text.as_str(), composer.cursor), ("hello", 4));
    // The caret moved without a change of text: the next key brings it over.
    press(h, Key::Home, Mods::NONE);
    h.type_text(">");
    h.idle();
    assert_eq!(field_text(h, msg::COMPOSER), ">hello");
    assert_eq!(composer_model(h), ">hello");
}

// ---------------------------------------------------------------- menus

#[test]
fn reply_picked_by_number_from_the_message_menu_shows_the_reply_banner() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    open_message_menu(h);
    let Some(Modal::Menu(menu)) = h.shell.presenter().modals().last().cloned() else {
        panic!("a menu")
    };
    let reply = menu
        .items
        .iter()
        .position(|item| item.label == "Reply")
        .expect("a Reply item");
    let digit = char::from_digit(reply as u32 + 1, 10).expect("among the first nine");
    press(h, Key::Char(digit), Mods::NONE);
    assert_eq!(h.harness.ui.layer_count(), 0);
    assert!(h.shell.presenter().modals().is_empty());
    assert!(h
        .shell
        .presenter()
        .composer()
        .expect("a composer")
        .banner
        .is_some());
}

#[test]
fn reply_from_the_message_menu_shows_the_reply_banner() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    open_message_menu(h);
    assert_eq!(h.harness.ui.layer_count(), 1);
    let Some(Modal::Menu(menu)) = h.shell.presenter().modals().last().cloned() else {
        panic!("a menu")
    };
    let reply = menu
        .items
        .iter()
        .position(|item| item.label == "Reply")
        .expect("a Reply item");
    for _ in menu.selected..reply {
        press(h, Key::Down, Mods::NONE);
    }
    press(h, Key::Enter, Mods::NONE);
    assert_eq!(h.harness.ui.layer_count(), 0);
    assert!(
        h.shell.presenter().modals().is_empty(),
        "{menu:?} {:?}",
        h.shell.presenter().modals()
    );
    assert!(h
        .shell
        .presenter()
        .composer()
        .expect("a composer")
        .banner
        .is_some());
    assert_eq!(h.shell.presenter().context(), Context::Composer);
}

#[test]
fn a_menu_closed_by_clicking_beside_it_is_closed_in_the_presenter_too() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    open_message_menu(h);
    let list = rect::<List>(h, msg::CHAT_LIST);
    h.click(list.x + 20, list.bottom() - 20);
    assert_eq!(h.harness.ui.layer_count(), 0);
    press(h, Key::F(12), Mods::NONE);
    assert!(h.shell.presenter().modals().is_empty());
    assert_ne!(h.shell.presenter().context(), Context::Menu);
    // The click was eaten by the menu: no other chat was opened.
    assert_eq!(
        h.shell.presenter().conversation().map(|c| c.chat),
        Some(ids::CAROL)
    );
}

// ---------------------------------------------------------------- forms

#[test]
fn a_group_is_created_through_the_new_chat_sheet() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::Char('n'), Mods::CTRL);
    assert!(matches!(h.shell.presenter().modals(), [Modal::Sheet(_)]));
    click_sheet_line(h, "Create a group");
    assert!(top_is_form(h));
    assert_eq!(
        h.harness.ui.layer_count(),
        2,
        "the sheet stays under the form"
    );
    h.type_text("Book club");
    assert_eq!(field_text(h, LayerIds::at(1).field(0)), "Book club");
    for _ in 0..4 {
        if !top_is_form(h) {
            break;
        }
        press(h, Key::Enter, Mods::NONE);
    }
    wait_until(h, |h| chat_open_named(h, "Book club"));
    assert!(h.shell.presenter().modals().is_empty());
    assert_eq!(h.harness.ui.layer_count(), 0);
}

#[test]
fn a_pasted_link_connects_to_a_new_contact() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::Char('n'), Mods::CTRL);
    click_sheet_line(h, "Connect via a link");
    assert!(top_is_form(h));
    h.harness.ui.clipboard().set_text(ids::CONTACT_LINK);
    press(h, Key::Char('v'), Mods::CTRL);
    let depth = h.shell.presenter().modals().len() - 1;
    assert_eq!(
        field_text(h, LayerIds::at(depth).field(0)),
        ids::CONTACT_LINK
    );
    press(h, Key::Enter, Mods::NONE);
    assert!(
        matches!(h.shell.presenter().modals().last(), Some(Modal::Menu(_))),
        "the plan is asked about first"
    );
    // "Connect with your profile"; by number, since Enter in a menu is lost
    // (see the ignored reply test).
    press(h, Key::Char('1'), Mods::NONE);
    // The layers close when the connection was started, a moment later.
    wait_until(h, |h| h.shell.presenter().modals().is_empty());
    assert_eq!(h.harness.ui.layer_count(), 0);
    wait_until(h, |h| {
        h.shell
            .presenter()
            .chat_list()
            .rows
            .iter()
            .any(|row| row.title == "Zoe")
    });
}

#[test]
fn enter_in_the_connection_plan_connects() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::Char('n'), Mods::CTRL);
    click_sheet_line(h, "Connect via a link");
    h.harness.ui.clipboard().set_text(ids::CONTACT_LINK);
    press(h, Key::Char('v'), Mods::CTRL);
    press(h, Key::Enter, Mods::NONE);
    press(h, Key::Enter, Mods::NONE);
    let incognito = matches!(h.shell.presenter().modals().first(), Some(Modal::Sheet(sheet)) if sheet.lines.iter().any(|line| matches!(line, SheetLine::Toggle { on: true, .. })));
    assert!(!incognito, "nothing asked for incognito");
    wait_until(h, |h| h.shell.presenter().modals().is_empty());
    wait_until(h, |h| {
        h.shell
            .presenter()
            .chat_list()
            .rows
            .iter()
            .any(|row| row.title == "Zoe")
    });
}

// ---------------------------------------------------------------- scrolling

#[test]
fn scrolling_up_loads_older_messages_without_moving_what_is_on_screen() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    wheel_to_bottom(h);
    let first_loaded = loaded(h);
    let (x, y) = center(messages(h));
    let mut checked = false;
    for _ in 0..60 {
        let before = loaded(h);
        // The wheel turns and the frame is painted before the shell hears
        // of it, as in a window: the older rows arrive after this picture.
        h.harness.wheel(x, y, -150.0);
        let seen = list_pixels(h);
        h.idle();
        wait_until(h, |h| {
            !h.shell
                .presenter()
                .conversation()
                .is_some_and(|c| c.loading)
        });
        if loaded(h) > before {
            assert_same_picture(
                &list_pixels(h),
                &seen,
                "the rows on screen stayed where they were",
            );
            checked = true;
            break;
        }
    }
    assert!(
        checked && loaded(h) > first_loaded,
        "older messages were loaded"
    );
    assert!(
        rect::<Slot<Msg>>(h, msg::JUMP).w > 20,
        "the jump button shows while scrolled up"
    );

    let (jx, jy) = center(rect::<Slot<Msg>>(h, msg::JUMP));
    h.click(jx, jy);
    h.idle();
    h.harness.render();
    assert!(at_bottom(h));
    assert!(
        rect::<Slot<Msg>>(h, msg::JUMP).w < 20,
        "the jump button is gone at the end"
    );
}

#[test]
fn an_incoming_message_follows_the_end_only_when_it_is_in_view() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    wheel_to_bottom(h);
    let rows = row_count(h);
    rig.backend
        .receive_text(ids::BOB, "First news")
        .expect("received");
    wait_until(&mut rig.h, |h| row_count(h) == rows + 1);
    let h = &mut rig.h;
    h.harness.render();
    assert!(at_bottom(h), "at the end, the view follows");

    let (x, y) = center(messages(h));
    h.wheel(x, y, -400.0);
    h.idle();
    assert!(!at_bottom(h));
    let seen = list_pixels(h);
    rig.backend
        .receive_text(ids::BOB, "Second news")
        .expect("received");
    wait_until(&mut rig.h, |h| row_count(h) == rows + 2);
    let h = &mut rig.h;
    assert!(!at_bottom(h));
    assert_same_picture(&list_pixels(h), &seen, "scrolled up, the view stays");
}

// ---------------------------------------------------------------- keys

#[test]
fn page_up_in_the_composer_scrolls_the_conversation_not_the_chat_list() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    wheel_to_bottom(h);
    let cursor = h.shell.presenter().chat_list().selected;
    assert_eq!(h.shell.presenter().context(), Context::Composer);
    press(h, Key::PageUp, Mods::NONE);
    assert!(!at_bottom(h));
    assert_eq!(h.shell.presenter().chat_list().selected, cursor);
    assert_eq!(h.shell.presenter().context(), Context::Composer);
}

#[test]
fn ctrl_f_opens_the_chat_search_and_typing_goes_into_it() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    press(h, Key::Char('f'), Mods::CTRL);
    assert_eq!(h.shell.presenter().context(), Context::ChatSearch);
    assert_eq!(h.harness.ui.state().focus, Some(msg::CHAT_SEARCH));
    h.type_text("tomato");
    h.idle();
    assert_eq!(field_text(h, msg::CHAT_SEARCH), "tomato");
    let search = h
        .shell
        .presenter()
        .conversation()
        .and_then(|c| c.search)
        .expect("the search bar");
    assert_eq!(search.text, "tomato");
    assert_eq!(composer_model(h), "", "nothing went into the composer");
}

#[test]
fn escape_closes_layers() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::Char('n'), Mods::CTRL);
    assert_eq!(h.harness.ui.layer_count(), 1);
    press(h, Key::Escape, Mods::NONE);
    assert_eq!(h.harness.ui.layer_count(), 0);
    assert!(h.shell.presenter().modals().is_empty());
}

#[test]
fn f1_shows_the_help_and_any_key_closes_it() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::F(1), Mods::NONE);
    assert!(matches!(h.shell.presenter().modals(), [Modal::Help]));
    assert_eq!(h.harness.ui.layer_count(), 1);
    press(h, Key::Char('x'), Mods::NONE);
    assert!(h.shell.presenter().modals().is_empty());
    assert_eq!(h.harness.ui.layer_count(), 0);
}

// ---------------------------------------------------------------- the window

#[test]
fn a_narrow_window_shows_one_pane_and_the_back_button_returns_to_the_list() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    h.harness.resize(420, 700);
    h.idle();
    let conversation = messages(h);
    assert!(
        conversation.x >= 0 && conversation.right() <= 420,
        "{conversation:?}"
    );
    assert!(
        rect::<List>(h, msg::CHAT_LIST).right() <= 0,
        "the list is out of sight"
    );

    // The back button is the first thing in the header row.
    let header = rect::<Slot<Msg>>(h, msg::HEADER);
    h.click(header.x + 12 + 12, header.y + header.h / 2);
    h.idle();
    assert_eq!(h.shell.presenter().focus(), Focus::ChatList);
    let list = rect::<List>(h, msg::CHAT_LIST);
    assert!(list.x >= 0 && list.right() <= 420, "{list:?}");
    assert!(messages(h).right() <= 0, "the conversation is out of sight");
}

#[test]
fn a_dropped_file_becomes_the_attachment() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    let path: PathBuf =
        std::env::temp_dir().join(format!("caute-drop-{}.txt", std::process::id()));
    std::fs::write(&path, "dropped\n").expect("a temporary file");
    h.shell.file_dropped(path.clone(), &mut h.harness.ui);
    h.idle();
    let _ = std::fs::remove_file(&path);
    let composer = h.shell.presenter().composer().expect("a composer");
    assert!(composer
        .attachment
        .is_some_and(|name| name.contains("caute-drop")));
    assert!(h.shell.presenter().modals().is_empty());
}

#[test]
fn nothing_repaints_once_everything_settled() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    h.harness.render();
    h.idle();
    h.harness.paint_damage();
    // No time passes, so the caret does not blink either.
    h.idle();
    let damage = h.harness.paint_damage();
    assert!(damage.w == 0 || damage.h == 0, "repainted {damage:?}");
    assert!(h
        .shell
        .presenter()
        .conversation()
        .is_some_and(|c| matches!(c.rows.last(), Some(Row::Message(_)))));
}

// ---------------------------------------------------------------- a long unread run

/// Carol wrote more than a page while the user was away.
fn rig_with_unread(count: usize) -> Rig {
    let backend = FakeBackend::seeded();
    for n in 0..count {
        backend.receive_text(ids::CAROL, &format!("Unread line number {n}")).expect("received");
    }
    let mut rig = rig_with(backend);
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
    rig
}

fn detached(h: &Headless) -> bool {
    h.shell.presenter().state().open.as_ref().is_some_and(|open| open.detached)
}

fn top_message(h: &mut Headless) -> Option<String> {
    h.harness.ui.layout_now();
    let first = h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows().start)?;
    let rows = h.shell.presenter().conversation()?.rows;
    rows[first..].iter().find_map(|row| match row {
        Row::Message(message) => Some(message.text.to_plain()),
        _ => None,
    })
}

#[test]
fn a_chat_opens_at_its_first_unread_line_and_loads_newer_rows_below_without_moving() {
    let mut rig = rig_with_unread(150);
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    h.harness.render();
    assert!(detached(h), "the newest messages are not loaded yet");
    let view = h.shell.presenter().conversation().expect("open");
    let unread_row = view.first_unread.expect("an unread line");
    let visible = h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows()).expect("list");
    assert_eq!(visible.start, unread_row, "the unread line is at the top");
    assert_eq!(top_message(h).as_deref(), Some("Unread line number 0"));
    assert!(rect::<Slot<Msg>>(h, msg::JUMP).w > 20, "the jump button shows: the end is not loaded");

    // Down to the end of what is loaded: the next page comes in below.
    let (x, y) = center(messages(h));
    let mut grew = false;
    for _ in 0..40 {
        let before = loaded(h);
        h.harness.wheel(x, y, 300.0);
        let seen = list_pixels(h);
        h.idle();
        wait_until(h, |h| !h.shell.presenter().conversation().is_some_and(|c| c.loading));
        if loaded(h) > before {
            assert_same_picture(&list_pixels(h), &seen, "newer rows came in below what is on screen");
            grew = true;
            break;
        }
    }
    assert!(grew, "newer messages were loaded");

    // Jump to newest: the end is loaded and shown.
    let (jx, jy) = center(rect::<Slot<Msg>>(h, msg::JUMP));
    h.click(jx, jy);
    wait_until(h, |h| !detached(h) && !h.shell.presenter().conversation().is_some_and(|c| c.loading));
    h.idle();
    h.harness.render();
    assert!(at_bottom(h), "the newest message is in view");
    let last = h.shell.presenter().conversation().and_then(|c| match c.rows.last() {
        Some(Row::Message(message)) => Some(message.text.to_plain()),
        _ => None,
    });
    assert_eq!(last.as_deref(), Some("Unread line number 149"));
}

#[test]
fn down_and_up_move_the_chat_list_cursor_right_after_unlocking() {
    let mut rig = rig_with(FakeBackend::seeded().with_passphrase("right"));
    let h = &mut rig.h;
    wait_until(h, |h| matches!(h.shell.presenter().screen(), Screen::Unlock(view) if view.stage == UnlockStage::Prompt));
    h.type_text("right");
    // Enter and the arrows in one run, without waiting in between, as
    // fast fingers (or `xdotool`) send them: the arrows that come while
    // the database opens are kept for the chat list.
    h.key(Key::Enter, Mods::NONE);
    h.key(Key::Down, Mods::NONE);
    h.key(Key::Down, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().screen() == Screen::Main && !h.shell.presenter().chat_list().rows.is_empty());
    h.idle();
    assert_eq!(h.shell.presenter().chat_list().selected, Some(2), "focus {:?}", h.harness.ui.state().focus);
    h.key(Key::Up, Mods::NONE);
    h.idle();
    assert_eq!(h.shell.presenter().chat_list().selected, Some(1));
    h.harness.render();
    let painted = h.harness.ui.read::<List, _>(msg::CHAT_LIST, |list| list.visible_rows().contains(&1)).unwrap_or(false);
    assert!(painted, "the selected row is in view");
}

#[test]
fn a_sheet_scrolls_to_its_last_line_whatever_the_window_height() {
    for (opened, now) in [(430, 430), (700, 430), (430, 700), (520, 520)] {
        let mut rig = rig();
        let h = &mut rig.h;
        h.harness.resize(1000, opened);
        h.idle();
        press(h, Key::Char('n'), Mods::CTRL);
        h.harness.resize(1000, now);
        h.harness.render();
        let ids = LayerIds::at(0);
        let Some(Modal::Sheet(sheet)) = h.shell.presenter().modals().last().cloned() else {
            panic!("the new chat sheet");
        };
        let last = sheet.lines.iter().rposition(SheetLine::is_selectable).expect("a line to choose");
        let area = rect::<caute_ui::ScrollArea<Msg>>(h, ids.scroll());
        assert!(area.bottom() <= now, "the sheet fits the window ({opened} -> {now}): {area:?}");
        let (x, y) = center(area);
        for _ in 0..10 {
            h.wheel(x, y, 400.0);
        }
        h.idle();
        let line = rect::<Pressable<Msg>>(h, ids.line(last));
        assert!(
            line.bottom() <= area.bottom() && line.y >= area.y,
            "the last line can be scrolled into view ({opened} -> {now}): line {line:?}, area {area:?}"
        );
    }
}

#[test]
fn a_new_database_asks_for_its_passphrase_twice_in_the_window() {
    let mut rig = rig_with(FakeBackend::new());
    let h = &mut rig.h;
    let stage = |h: &Headless| match h.shell.presenter().screen() {
        Screen::Unlock(view) => Some(view.stage),
        _ => None,
    };
    wait_until(h, |h| matches!(stage(h), Some(UnlockStage::NewDatabase { repeat: false, .. })));
    assert_eq!(h.harness.ui.state().focus, Some(msg::PASSPHRASE));
    h.type_text("s3cret");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| matches!(stage(h), Some(UnlockStage::NewDatabase { repeat: true, .. })));
    assert_eq!(field_text(h, msg::PASSPHRASE), "", "the field is empty for the second time");
    h.type_text("s3cret");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| matches!(h.shell.presenter().screen(), Screen::FirstProfile(_)));
    h.harness.render();
}

// review F15
#[test]
fn a_refused_passphrase_leaves_no_dots_and_enter_does_not_go_on_without_encryption() {
    let mut rig = rig_with(FakeBackend::new());
    let h = &mut rig.h;
    let stage = |h: &Headless| match h.shell.presenter().screen() {
        Screen::Unlock(view) => Some(view.stage),
        _ => None,
    };
    wait_until(h, |h| matches!(stage(h), Some(UnlockStage::NewDatabase { repeat: false, .. })));
    // Refused twice for the same reason: the screen looks the same after it.
    for _ in 0..2 {
        h.type_text("pass word");
        press(h, Key::Enter, Mods::NONE);
        assert!(matches!(stage(h), Some(UnlockStage::NewDatabase { repeat: false, problem: Some(_) })));
        assert_eq!(field_text(h, msg::PASSPHRASE), "", "the refused passphrase is not shown any more");
    }
    press(h, Key::Enter, Mods::NONE);
    assert!(matches!(stage(h), Some(UnlockStage::NewDatabase { repeat: false, problem: Some(_) })));
    press(h, Key::Escape, Mods::NONE);
    assert_eq!(stage(h), Some(UnlockStage::NewDatabase { repeat: false, problem: None }));
}

#[test]
fn the_reports_of_a_group_show_in_a_sheet_and_the_count_on_its_row() {
    let backend = FakeBackend::seeded();
    let spam = backend.messages(ids::RUST).into_iter().last().expect("a message");
    let ChatRef::Group(group) = ids::RUST else { panic!("a group") };
    backend.receive_report(group, "carol", spam.id, "spam", "Selling coins.").expect("reported");
    let mut rig = rig_with(backend);
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
    let h = &mut rig.h;
    wait_until(h, |h| h.shell.presenter().chat_list().rows.iter().any(|row| row.chat == ids::RUST && row.reports == 1));
    open_chat(h, ids::RUST);
    h.shell.message(Msg::Do(caute_presentation::Intent::ShowReports(group)), &mut h.harness.ui);
    wait_until(h, |h| {
        matches!(h.shell.presenter().modals().last(), Some(Modal::Sheet(sheet)) if sheet.lines.iter().any(|line| matches!(line, SheetLine::Fact { value, .. } if value.contains("Selling coins"))))
    });
    assert_eq!(h.harness.ui.layer_count(), 1, "drawn as a layer");
    h.harness.render();
}

// ---------------------------------------------------------------- pictures

/// The garden picture Bob sent, with its file on this device.
fn garden(h: &Headless) -> caute_domain::MessageId {
    let view = h.shell.presenter().conversation().expect("a chat");
    view.rows
        .iter()
        .find_map(|row| match row {
            Row::Message(m) if m.file.as_ref().is_some_and(|f| f.name == "garden.jpg") => Some(m.id),
            _ => None,
        })
        .expect("the garden picture")
}

/// Opens Bob's chat and waits until the garden picture is drawn in its bubble.
fn open_garden(h: &mut Headless) -> caute_domain::MessageId {
    open_chat(h, ids::BOB);
    let id = garden(h);
    wheel_to_bottom(h);
    wait_until(h, |h| h.shell.presenter().conversation().is_some());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let index = h.shell.presenter().conversation().expect("a chat").rows.iter().position(|row| matches!(row, Row::Message(m) if m.id == id));
        let index = index.expect("the picture's row");
        h.harness.ui.with::<List, _>(msg::MESSAGES, |list| list.scroll_to(index, caute_ui::RowAlign::Center));
        h.idle();
        h.harness.render();
        if h.harness.ui.contains(msg::message_picture(id)) {
            let area = messages(h);
            let picture = rect::<Pressable<Msg>>(h, msg::message_picture(id));
            if picture.y >= area.y && picture.bottom() <= area.bottom() {
                return id;
            }
        }
        assert!(Instant::now() < deadline, "the picture is not drawn");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn avatars_are_decoded_once_and_shared_by_every_row() {
    let mut rig = rig();
    let h = &mut rig.h;
    h.harness.render();
    let first = h.shell.avatars().decodes();
    assert!(first > 0, "the chat list shows pictures");
    assert_eq!(first, h.shell.avatars().len(), "one decode per picture");
    // Open Bob (his picture is in the header too), let a row change and
    // everything be built and painted again.
    open_chat(h, ids::BOB);
    rig.backend.receive_text(ids::CAROL, "Hello again").expect("received");
    let h = &mut rig.h;
    wait_until(h, |h| h.shell.presenter().chat_list().rows.iter().any(|row| row.preview.contains("Hello again")));
    h.harness.ui.invalidate();
    h.harness.render();
    // The user's own picture came with their messages; no other was decoded, and none twice.
    assert_eq!(h.shell.avatars().decodes(), first + 1);
    assert_eq!(h.shell.avatars().decodes(), h.shell.avatars().len(), "one decode per picture");
}

#[test]
fn a_received_picture_has_no_file_buttons_and_opens_whole_until_escape() {
    let mut rig = rig();
    let h = &mut rig.h;
    let id = open_garden(h);
    assert!(!h.harness.ui.contains(msg::file_buttons(id)), "no Open file / Save buttons under the picture");
    // Opening and saving are still in the message's menu.
    let actions = match h.shell.presenter().conversation().unwrap().rows.iter().find(|r| matches!(r, Row::Message(m) if m.id == id)) {
        Some(Row::Message(m)) => m.actions.clone(),
        _ => unreachable!(),
    };
    assert!(actions.contains(&caute_presentation::MessageAction::OpenFile) && actions.contains(&caute_presentation::MessageAction::SaveFile));

    let (x, y) = center(rect::<Pressable<Msg>>(h, msg::message_picture(id)));
    h.click(x, y);
    h.idle();
    assert_eq!(h.shell.picture_shown(), Some(id));
    assert_eq!(h.harness.ui.layer_count(), 1);
    // The whole file comes in place of the preview: 480×320, not scaled up.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.idle();
        let size = rect::<Slot<Msg>>(h, msg::PICTURE);
        if size.w == 480 && size.h == 320 {
            break;
        }
        assert!(Instant::now() < deadline, "the whole picture did not come: {size:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    // A click on the picture keeps it; Esc closes it.
    let (x, y) = center(rect::<Slot<Msg>>(h, msg::PICTURE));
    h.click(x, y);
    h.idle();
    assert_eq!(h.shell.picture_shown(), Some(id));
    press(h, Key::Escape, Mods::NONE);
    assert_eq!(h.shell.picture_shown(), None);
    assert_eq!(h.harness.ui.layer_count(), 0);
    assert!(h.shell.presenter().conversation().is_some(), "Esc closed only the picture");

    // A click beside the picture closes it too.
    let (x, y) = center(rect::<Pressable<Msg>>(h, msg::message_picture(id)));
    h.click(x, y);
    h.idle();
    assert_eq!(h.shell.picture_shown(), Some(id));
    h.click(30, 30);
    h.idle();
    assert_eq!(h.shell.picture_shown(), None);
    assert_eq!(h.harness.ui.layer_count(), 0);
}

// ---------------------------------------------------------------- read marks

fn bob_unread(h: &Headless) -> u32 {
    h.shell.presenter().chat_list().rows.iter().find(|row| row.chat == ids::BOB).map_or(0, |row| row.unread)
}

#[test]
fn opening_a_chat_marks_the_rows_shown_read() {
    let mut rig = rig();
    let h = &mut rig.h;
    assert_eq!(bob_unread(h), 2);
    open_chat(h, ids::BOB);
    wait_until(h, |h| bob_unread(h) == 0);
}

#[test]
fn an_unfocused_window_marks_nothing_read() {
    let mut rig = rig();
    let h = &mut rig.h;
    h.shell.window_focused(false);
    assert_eq!(bob_unread(h), 2);
    open_chat(h, ids::BOB);
    for _ in 0..10 {
        h.idle();
        std::thread::sleep(Duration::from_millis(5));
    }
    let (x, y) = center(messages(h));
    h.wheel(x, y, 300.0);
    h.idle();
    assert_eq!(bob_unread(h), 2, "nothing was read while the window was in the background");
    h.shell.window_focused(true);
    wait_until(h, |h| bob_unread(h) == 0);
}

// ---------------------------------------------------------------- settings and links

#[test]
fn the_privacy_page_offers_the_notification_preview() {
    let mut rig = rig();
    let h = &mut rig.h;
    let intent = caute_presentation::Intent::Settings(caute_presentation::SettingsIntent::Show(caute_presentation::SettingsPage::Privacy));
    h.shell.message(Msg::Do(intent), &mut h.harness.ui);
    wait_until(h, |h| format!("{:?}", h.shell.presenter().modals().last()).contains("Show preview"));
    assert_eq!(h.harness.ui.layer_count(), 1, "drawn as a layer");
}

/// Bob's chat open with a message whose link text is not its target. The
/// fake formats no `[text](url)`, so the core's formatting of
/// `[the docs](https://other.example)` is given here.
fn rig_with_named_link(rig: Rig) -> Rig {
    let mut rig = rig;
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
    open_chat(&mut rig.h, ids::BOB);
    let mut message = rig.backend.messages(ids::BOB).into_iter().last().expect("a message");
    message.id = caute_domain::MessageId(900_000);
    message.text = caute_domain::FormattedText(vec![caute_domain::Span {
        text: "the docs".to_owned(),
        format: caute_domain::Format::Link { target: "https://other.example".to_owned() },
    }]);
    message.file = None;
    message.content = caute_domain::Content::Text;
    message.quote = None;
    message.reactions.clear();
    rig.backend.push(caute_application::events::DomainEvent::MessagesAdded { chat: ids::BOB, messages: vec![message] });
    wait_until(&mut rig.h, |h| {
        h.shell.presenter().conversation().is_some_and(|c| c.rows.iter().any(|r| matches!(r, Row::Message(m) if m.id == caute_domain::MessageId(900_000))))
    });
    wheel_to_bottom(&mut rig.h);
    rig
}

/// Clicks along the bottom of the conversation until the link asks "Open link?".
fn click_named_link(h: &mut Headless) {
    let area = messages(h);
    for y in (area.bottom() - 70..area.bottom() - 4).rev().step_by(3) {
        for x in (area.x + 20..area.x + 120).step_by(6) {
            h.click(x, y);
            h.idle();
            if let Some(Modal::Confirm(confirm)) = h.shell.presenter().modals().last() {
                assert!(confirm.title.contains("Open link"), "{confirm:?}");
                return;
            }
            assert!(h.shell.presenter().modals().is_empty(), "{:?}", h.shell.presenter().modals());
        }
    }
    panic!("the link asked nothing");
}

#[test]
fn a_link_whose_text_is_not_its_target_asks_first() {
    let mut rig = rig_with_named_link(rig_with(FakeBackend::seeded()));
    click_named_link(&mut rig.h);
    assert!(rig.backend.opened().is_empty(), "nothing opened before the answer");
}

/// The "Open link?" question with the system's fonts, for a screenshot:
/// `CAUTE_SHOTS=<folder> cargo test ... -- --ignored link_confirmation_screenshot`.
/// (`--render` cannot show it: the demo's formatter makes no such link.)
#[test]
#[ignore = "writes a screenshot"]
fn link_confirmation_screenshot() {
    let folder = std::env::var("CAUTE_SHOTS").expect("CAUTE_SHOTS names the folder");
    let backend = FakeBackend::demo();
    let app = App::new(backend.ports());
    let options = Options { divider: 320.0, style: Some(caute_presentation::UiStyle::Normal), ..Options::default() };
    let h = Headless::new(Arc::clone(&app), options, (1280, 800), Theme::light(), Rc::new(caute_ui::draw::FontSet::system()));
    let mut rig = Rig { backend, app, h };
    // The demo asks for its passphrase first.
    if matches!(rig.h.shell.presenter().screen(), Screen::Unlock(_)) {
        rig.h.type_text("demo");
        press(&mut rig.h, Key::Enter, Mods::NONE);
    }
    let mut rig = rig_with_named_link(rig);
    click_named_link(&mut rig.h);
    rig.h.harness.render();
    rig.h.save_png(&PathBuf::from(folder).join("link-confirm.png")).expect("saved");
}

// ---------------------------------------------------------------- styles and key modes

#[test]
fn the_style_changes_at_run_time_and_keeps_the_open_chat_and_its_place() {
    use caute_presentation::{Intent, AppearanceIntent, UiStyle};
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    h.harness.render();
    // Scrolled away from the end: the place must survive the change.
    press(h, Key::PageUp, Mods::NONE);
    h.harness.render();
    let visible = |h: &mut Headless| h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows()).expect("list");
    let top = visible(h).start;
    for style in [UiStyle::Minimal, UiStyle::Normal] {
        h.shell.message(Msg::Do(Intent::Appearance(AppearanceIntent::SetStyle(style))), &mut h.harness.ui);
        h.idle();
        h.harness.render();
        assert_eq!(h.shell.presenter().appearance().style, style);
        assert_eq!(h.shell.presenter().conversation().map(|c| c.chat), Some(ids::BOB), "{style:?}: the chat stays open");
        assert_eq!(visible(h).start, top, "{style:?}: the top message stays at the top");
        let look = h.harness.ui.theme().look;
        let expected = match style {
            UiStyle::Minimal => caute_ui::draw::Look::Terminal,
            UiStyle::Normal => caute_ui::draw::Look::Soft,
        };
        assert_eq!(look, expected);
    }
    wait_until(h, |h| h.shell.presenter().preference(caute_presentation::appearance::PREF_UI_STYLE).as_deref() == Some("normal"));
    // The colours follow F8 in every style, and are kept.
    let dark = h.shell.dark();
    press(h, Key::F(8), Mods::NONE);
    assert_eq!(h.shell.dark(), !dark);
    assert_eq!(h.harness.ui.theme().dark, !dark);
}

#[test]
fn vim_keys_go_through_the_presenter_and_standard_keys_stay_as_they_were() {
    use caute_presentation::{Intent, KeyMode, AppearanceIntent};
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    // Standard: the composer has the keys; letters are typed.
    assert_eq!(h.shell.presenter().context(), Context::Composer);
    h.type_text("j");
    h.idle();
    assert_eq!(h.shell.presenter().composer().unwrap().text, "j");
    press(h, Key::Backspace, Mods::NONE);
    h.shell.message(Msg::Do(Intent::Appearance(AppearanceIntent::SetKeyMode(KeyMode::Vim))), &mut h.harness.ui);
    h.idle();
    // Esc: NORMAL in the conversation; k selects; i writes again.
    press(h, Key::Escape, Mods::NONE);
    assert_eq!(h.shell.presenter().context(), Context::Conversation);
    assert_eq!(h.shell.presenter().status_line().mode, Some("NORMAL"));
    press(h, Key::Char('k'), Mods::NONE);
    assert!(h.shell.presenter().conversation().unwrap().selected.is_some());
    press(h, Key::Char('i'), Mods::NONE);
    assert_eq!(h.shell.presenter().context(), Context::Composer);
    assert_eq!(h.shell.presenter().composer().unwrap().text, "", "i is not typed");
    // Alt+2 opens the second chat in either mode.
    let second = h.shell.presenter().chat_list().rows[1].chat;
    press(h, Key::Char('2'), Mods { alt: true, ..Mods::NONE });
    assert_eq!(h.shell.presenter().conversation().map(|c| c.chat), Some(second));
}

#[test]
fn a_slash_command_typed_in_the_field_runs_and_tab_completes_it() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    h.type_text("/set");
    h.idle();
    assert!(h.shell.presenter().composer().unwrap().commands.is_some());
    press(h, Key::Tab, Mods::NONE);
    assert_eq!(h.harness.ui.read::<Field, _>(msg::COMPOSER, |field| field.text().to_owned()).as_deref(), Some("/settings"));
    press(h, Key::Enter, Mods::NONE);
    assert!(matches!(h.shell.presenter().modals().last(), Some(Modal::Sheet(_))), "the settings opened");
}

#[test]
fn rows_reported_as_shown_are_the_visible_ones_with_the_shorter_rows() {
    let mut rig = rig_with_unread(30);
    open_chat(&mut rig.h, ids::CAROL);
    let h = &mut rig.h;
    h.harness.render();
    h.idle();
    let visible = h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows()).expect("list");
    let rows = h.shell.presenter().conversation().expect("open").rows;
    let shown: Vec<_> = rows[visible.clone()]
        .iter()
        .filter_map(|row| match row {
            Row::Message(message) => Some(message.id),
            _ => None,
        })
        .collect();
    assert!(shown.len() >= 15, "one-line messages are short: {} shown", shown.len());
    wait_until(h, |h| {
        let open = h.shell.presenter().state().open.clone().expect("open");
        shown.iter().all(|id| open.messages.iter().any(|m| m.id == *id && !m.is_unread()))
    });
    let open = h.shell.presenter().state().open.clone().expect("open");
    let below = open.messages.iter().filter(|m| m.is_unread()).count();
    assert!(below > 0, "messages under the screen stay unread");
}

/// Findings of a code review, each reproduced here first.
#[path = "tests_review.rs"]
mod review;

#[path = "tests_reactions.rs"]
mod reactions;
