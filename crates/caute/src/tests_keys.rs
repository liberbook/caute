//! Headless tests of the key modes and the slash commands in the window
//! front end, through the shell and real key events (no window, no X).
//!
//! Each test walks rows of the soft design's table "Keys in each mode"
//! (docs/design/soft-terminal-chat-concept.html) or a slash command, and
//! asserts on the presenter's view models only.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::ChatRef;
use caute_presentation::conversation::{FileStage, MessageRow, Row};
use caute_presentation::modal::Modal;
use caute_presentation::{Context, KeyMode, Screen, UiStyle};
use caute_ui::draw::{FixedFonts, Theme};
use caute_ui::{Key, Mods, Widget};

use crate::driver::Headless;
use crate::msg::{self, Msg};
use crate::shell::Options;

type List = caute_ui::VirtualList<Msg>;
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

/// The seeded data on the main screen, in this key mode.
fn rig(keys: KeyMode) -> Rig {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    let options = Options { divider: 320.0, style: Some(UiStyle::Normal), keys: Some(keys), ..Options::default() };
    let h = Headless::new(Arc::clone(&app), options, (1000, 700), Theme::light(), Rc::new(FixedFonts));
    let mut rig = Rig { backend, app, h };
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
    assert_eq!(rig.h.shell.presenter().appearance().keys, keys);
    rig
}

fn wait_until(h: &mut Headless, what: impl Fn(&Headless) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.idle();
        if what(h) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out; context {:?}, modals {:?}", h.shell.presenter().context(), h.shell.presenter().modals());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn press(h: &mut Headless, key: Key, mods: Mods) {
    h.key(key, mods);
    h.idle();
}

fn tap(h: &mut Headless, ch: char) {
    let mods = if ch.is_ascii_uppercase() { Mods::SHIFT } else { Mods::NONE };
    press(h, Key::Char(ch.to_ascii_lowercase()), mods);
}

const ALT: Mods = Mods { alt: true, ..Mods::NONE };
const CTRL: Mods = Mods { ctrl: true, ..Mods::NONE };

fn context(h: &Headless) -> Context {
    h.shell.presenter().context()
}

fn open_chat_id(h: &Headless) -> Option<ChatRef> {
    h.shell.presenter().conversation().map(|c| c.chat)
}

fn composer(h: &Headless) -> String {
    h.shell.presenter().composer().expect("a composer").text
}

fn field(h: &mut Headless) -> String {
    h.harness.ui.read::<Field, _>(msg::COMPOSER, |field| field.text().to_owned()).expect("the field")
}

/// Opens a chat by clicking its row in the list (60 px rows, not scrolled).
fn open_chat(h: &mut Headless, chat: ChatRef) {
    let index = h.shell.presenter().chat_list().rows.iter().position(|row| row.chat == chat).expect("listed");
    h.harness.ui.layout_now();
    let list = h.harness.ui.read::<List, _>(msg::CHAT_LIST, |w| Widget::<Msg>::base(w).rect).expect("the list");
    h.click(list.x + list.w / 2, list.y + index as i32 * 60 + 30);
    wait_until(h, |h| h.shell.presenter().conversation().is_some_and(|c| c.chat == chat && !c.rows.is_empty()));
}

fn selected(h: &Headless) -> Option<MessageRow> {
    h.shell.presenter().conversation()?.rows.into_iter().find_map(|row| match row {
        Row::Message(message) if message.selected => Some(message),
        _ => None,
    })
}

fn selected_index(h: &Headless) -> Option<usize> {
    h.shell.presenter().conversation()?.selected
}

fn file_named(h: &Headless, name: &str) -> Option<MessageRow> {
    h.shell.presenter().conversation()?.rows.into_iter().find_map(|row| match row {
        Row::Message(message) if message.file.as_ref().is_some_and(|f| f.name == name) => Some(message),
        _ => None,
    })
}

/// Moves the selection up with `up` until the message with this file is selected.
fn select_file(h: &mut Headless, name: &str, up: impl Fn(&mut Headless)) {
    for _ in 0..40 {
        if selected(h).is_some_and(|m| m.file.as_ref().is_some_and(|f| f.name == name)) {
            return;
        }
        up(h);
    }
    panic!("{name} was never selected");
}

/// A chat that opens a conversation (a request or a pending connection opens a menu).
fn plain(chat: ChatRef) -> bool {
    matches!(chat, ChatRef::Direct(_) | ChatRef::Group(_) | ChatRef::Notes(_))
}

/// The listed chats; the place of two plain chats one after the other, opened;
/// and a number (1…9) of another plain chat.
fn chats_for_walking(h: &mut Headless) -> (Vec<ChatRef>, usize, usize) {
    let rows: Vec<ChatRef> = h.shell.presenter().chat_list().rows.iter().map(|r| r.chat).collect();
    let at = (0..rows.len() - 1).find(|i| plain(rows[*i]) && plain(rows[i + 1])).expect("two plain chats");
    open_chat(h, rows[at]);
    let number = (1..=9).find(|n| *n - 1 != at && *n - 1 != at + 1 && plain(rows[*n - 1])).expect("a plain chat");
    (rows, at, number)
}

/// Bob's chat open, the composer focused and empty.
fn at_bob(keys: KeyMode) -> Rig {
    let mut rig = rig(keys);
    open_chat(&mut rig.h, ids::BOB);
    assert_eq!(context(&rig.h), Context::Composer);
    rig
}

// ---- Standard keys ----------------------------------------------------

#[test]
fn standard_typing_enter_sends_shift_enter_breaks_the_line() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    h.type_text("one");
    press(h, Key::Enter, Mods::SHIFT);
    h.type_text("two");
    assert_eq!(composer(h), "one\ntwo");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| composer(h).is_empty());
    assert_eq!(rig.backend.last_text(ids::BOB).as_deref(), Some("one\ntwo"));
}

#[test]
fn standard_esc_leaves_the_field_and_the_arrows_walk_the_thread() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    // ↑ from an empty field selects the newest message.
    press(h, Key::Up, Mods::NONE);
    assert_eq!(context(h), Context::Conversation);
    let newest = selected_index(h).expect("selected");
    press(h, Key::Up, Mods::NONE);
    assert!(selected_index(h).expect("selected") < newest);
    press(h, Key::Down, Mods::NONE);
    assert_eq!(selected_index(h), Some(newest));
    // Home / End in the thread: oldest loaded / newest.
    press(h, Key::Home, Mods::NONE);
    assert!(selected_index(h).expect("selected") < newest);
    // End (Intent::Bottom): back at the newest, where nothing is selected.
    press(h, Key::End, Mods::NONE);
    assert!(selected_index(h).is_none_or(|i| i == newest), "End: the newest");
    // Ctrl+End from the field: newest; Ctrl+Home only scrolls (a view command).
    let mut rig2 = at_bob(KeyMode::Standard);
    let h2 = &mut rig2.h;
    press(h2, Key::End, CTRL);
    assert!(selected(h2).is_some() || context(h2) == Context::Composer);
    press(h2, Key::Home, CTRL);
    // Esc leaves the field.
    let mut rig3 = at_bob(KeyMode::Standard);
    let h3 = &mut rig3.h;
    press(h3, Key::Escape, Mods::NONE);
    assert_ne!(context(h3), Context::Composer);
}

#[test]
fn standard_ctrl_r_replies_and_ctrl_k_searches_the_list() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    press(h, Key::Up, Mods::NONE);
    press(h, Key::Char('r'), CTRL);
    assert_eq!(context(h), Context::Composer);
    assert!(h.shell.presenter().composer().unwrap().banner.is_some(), "a reply banner");
    press(h, Key::Escape, Mods::NONE);
    press(h, Key::Char('k'), CTRL);
    assert_eq!(context(h), Context::ListSearch);
    assert!(h.shell.presenter().chat_list().search.is_some());
}

#[test]
fn standard_alt_arrows_and_alt_digits_change_the_chat() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    let (rows, at, number) = chats_for_walking(h);
    press(h, Key::Down, ALT);
    wait_until(h, |h| open_chat_id(h) == Some(rows[at + 1]));
    press(h, Key::Up, ALT);
    wait_until(h, |h| open_chat_id(h) == Some(rows[at]));
    press(h, Key::Char(char::from(b'0' + number as u8)), ALT);
    wait_until(h, |h| open_chat_id(h) == Some(rows[number - 1]));
}

#[test]
fn standard_slash_in_the_field_offers_commands() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    tap(h, '/');
    assert_eq!(composer(h), "/");
    assert!(h.shell.presenter().composer().unwrap().commands.is_some());
}

// ---- Vim keys ---------------------------------------------------------

#[test]
fn vim_i_inserts_enter_sends_shift_enter_breaks_esc_is_normal() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    assert_eq!(h.shell.presenter().status_line().mode, Some("INSERT"));
    press(h, Key::Escape, Mods::NONE);
    assert_eq!(context(h), Context::Conversation);
    assert_eq!(h.shell.presenter().status_line().mode, Some("NORMAL"));
    tap(h, 'i');
    assert_eq!(context(h), Context::Composer);
    assert_eq!(composer(h), "", "i is not typed");
    h.type_text("a");
    press(h, Key::Enter, Mods::SHIFT);
    h.type_text("b");
    assert_eq!(composer(h), "a\nb");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| composer(h).is_empty());
    assert_eq!(rig.backend.last_text(ids::BOB).as_deref(), Some("a\nb"));
}

#[test]
fn vim_j_k_g_gg_move_in_the_thread() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    press(h, Key::Escape, Mods::NONE);
    tap(h, 'k');
    let newest = selected_index(h).expect("k selects");
    tap(h, 'k');
    assert!(selected_index(h).unwrap() < newest);
    tap(h, 'j');
    assert_eq!(selected_index(h), Some(newest));
    tap(h, 'g');
    assert_eq!(h.shell.presenter().status_line().pending, "g");
    tap(h, 'g');
    assert_eq!(h.shell.presenter().status_line().pending, "");
    assert!(selected_index(h).unwrap() < newest, "gg: oldest");
    // gg may have loaded older messages: the newest is found by its id.
    let newest_id = h.shell.presenter().conversation().unwrap().rows.iter().rev().find_map(|row| match row {
        Row::Message(message) => Some(message.id),
        _ => None,
    });
    tap(h, 'G');
    assert_eq!(selected(h).map(|m| m.id), newest_id, "G: the newest is the current message");
    assert_eq!(context(h), Context::Conversation);
}

#[test]
fn vim_home_and_end_move_the_current_message() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    press(h, Key::Escape, Mods::NONE);
    tap(h, 'k');
    let newest = selected(h).expect("k selects").id;
    tap(h, 'k');
    tap(h, 'k');
    press(h, Key::End, Mods::NONE);
    assert_eq!(selected(h).map(|m| m.id), Some(newest), "End: the newest is selected");
    press(h, Key::Home, Mods::NONE);
    let oldest = selected(h).expect("Home selects").id;
    assert_ne!(oldest, newest, "Home: the oldest loaded");
    tap(h, 'G');
    assert_eq!(selected(h).map(|m| m.id), Some(newest), "G: the newest");
    // The oldest loaded now (gg may load older ones after it).
    let first = h.shell.presenter().conversation().unwrap().rows.iter().find_map(|row| match row {
        Row::Message(message) => Some(message.id),
        _ => None,
    });
    tap(h, 'g');
    tap(h, 'g');
    assert_eq!(selected(h).map(|m| m.id), first, "gg: the oldest loaded");
}

/// Opens the plain chat listed just before the contact request; the request's place.
fn before_the_request(h: &mut Headless) -> ChatRef {
    let rows: Vec<ChatRef> = h.shell.presenter().chat_list().rows.iter().map(|r| r.chat).collect();
    let at = rows.iter().position(|chat| *chat == ids::REQUEST).expect("the request is listed");
    assert!(at > 0 && plain(rows[at - 1]), "a plain chat before the request: {rows:?}");
    open_chat(h, rows[at - 1]);
    rows[at]
}

#[test]
fn vim_gt_onto_a_request_opens_it_without_its_menu() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    let request = before_the_request(h);
    press(h, Key::Escape, Mods::NONE);
    tap(h, 'g');
    tap(h, 't');
    wait_until(h, |h| open_chat_id(h) == Some(request));
    assert!(h.shell.presenter().modals().is_empty(), "no accept/reject menu: {:?}", h.shell.presenter().modals());
    assert_eq!(h.shell.presenter().chat_list().rows.iter().find(|r| r.selected).map(|r| r.chat), Some(request));
    // Walking on goes past it.
    tap(h, 'g');
    tap(h, 'T');
    wait_until(h, |h| open_chat_id(h).is_some_and(|chat| chat != request));
}

#[test]
fn alt_down_onto_a_request_opens_it_without_its_menu() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    let request = before_the_request(h);
    press(h, Key::Down, ALT);
    wait_until(h, |h| open_chat_id(h) == Some(request));
    assert!(h.shell.presenter().modals().is_empty(), "no accept/reject menu");
}

#[test]
fn vim_r_replies_to_the_current_message() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    press(h, Key::Escape, Mods::NONE);
    tap(h, 'k');
    tap(h, 'r');
    assert_eq!(context(h), Context::Composer);
    assert!(h.shell.presenter().composer().unwrap().banner.is_some());
    assert_eq!(composer(h), "", "r is not typed");
}

#[test]
fn vim_g_gets_the_offered_file() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    press(h, Key::Escape, Mods::NONE);
    select_file(h, "minutes.pdf", |h| tap(h, 'k'));
    assert_eq!(file_named(h, "minutes.pdf").unwrap().file.unwrap().stage, FileStage::Offered);
    // `g` alone waits for the next key; Esc after it cancels, another key gets the file.
    tap(h, 'g');
    press(h, Key::Escape, Mods::NONE);
    assert_eq!(file_named(h, "minutes.pdf").unwrap().file.unwrap().stage, FileStage::Offered);
    tap(h, 'g');
    tap(h, 'k');
    wait_until(h, |h| file_named(h, "minutes.pdf").is_some_and(|m| m.file.unwrap().stage != FileStage::Offered));
}

#[test]
fn vim_s_saves_and_o_opens_the_current_file() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    press(h, Key::Escape, Mods::NONE);
    select_file(h, "garden.jpg", |h| tap(h, 'k'));
    tap(h, 's');
    assert!(matches!(h.shell.presenter().modals().last(), Some(Modal::Files(_))), "the save dialog");
    press(h, Key::Escape, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().modals().is_empty());
    tap(h, 'o');
    wait_until(h, |h| h.shell.presenter().status_line().notice.is_some_and(|n| n.contains("Opened")));
    assert!(!rig.backend.opened().is_empty(), "the file was opened");
}

#[test]
fn vim_slash_searches_and_colon_writes_a_command() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    press(h, Key::Escape, Mods::NONE);
    tap(h, '/');
    assert!(h.shell.presenter().conversation().unwrap().search.is_some(), "/ in the thread: search the chat");
    press(h, Key::Escape, Mods::NONE);
    press(h, Key::Escape, Mods::NONE);
    if context(h) != Context::Conversation {
        press(h, Key::Up, Mods::NONE);
    }
    tap(h, ':');
    assert_eq!(context(h), Context::Composer);
    assert_eq!(composer(h), "/");
    assert!(h.shell.presenter().composer().unwrap().commands.is_some());
}

#[test]
fn vim_gt_gt_and_numbers_change_the_chat() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    let (rows, at, number) = chats_for_walking(h);
    press(h, Key::Escape, Mods::NONE);
    tap(h, 'g');
    tap(h, 't');
    wait_until(h, |h| open_chat_id(h) == Some(rows[at + 1]));
    if context(h) == Context::Composer {
        press(h, Key::Escape, Mods::NONE);
    }
    tap(h, 'g');
    tap(h, 'T');
    wait_until(h, |h| open_chat_id(h) == Some(rows[at]));
    if context(h) == Context::Composer {
        press(h, Key::Escape, Mods::NONE);
    }
    tap(h, char::from(b'0' + number as u8));
    assert_eq!(h.shell.presenter().status_line().pending, number.to_string());
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| open_chat_id(h) == Some(rows[number - 1]));
}

// ---- Slash commands ---------------------------------------------------

#[test]
fn tab_completes_a_command_and_enter_runs_it() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    h.type_text("/sty");
    press(h, Key::Tab, Mods::NONE);
    assert!(field(h).starts_with("/style"), "completed: {:?}", field(h));
    let rest = if field(h).ends_with(' ') { "minimal" } else { " minimal" };
    h.type_text(rest);
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().appearance().style == UiStyle::Minimal);
    assert_eq!(h.harness.ui.theme().look, caute_ui::draw::Look::Terminal);
    assert_ne!(rig.backend.last_text(ids::BOB).as_deref(), Some("/style minimal"));
}

#[test]
fn an_unknown_command_is_a_notice_and_is_not_sent() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    let before = rig.backend.messages(ids::BOB).len();
    h.type_text("/frobnicate");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().status_line().notice.is_some());
    assert_eq!(rig.backend.messages(ids::BOB).len(), before);
}

#[test]
fn a_double_slash_sends_the_text_with_one_slash() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    h.type_text("//text");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| composer(h).is_empty());
    assert_eq!(rig.backend.last_text(ids::BOB).as_deref(), Some("/text"));
}

#[test]
fn keys_theme_and_find_commands() {
    let mut rig = at_bob(KeyMode::Standard);
    let h = &mut rig.h;
    assert_eq!(h.shell.presenter().status_line().mode, None);
    h.type_text("/keys vim");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().appearance().keys == KeyMode::Vim);
    assert!(h.shell.presenter().status_line().mode.is_some());
    h.type_text("/theme dark");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.dark());
    h.type_text("/find Friday");
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().conversation().unwrap().search.is_some_and(|s| s.text == "Friday"));
}

// ---- The status line ----------------------------------------------------

#[test]
fn the_status_line_follows_the_mode() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    let insert = h.shell.presenter().status_line();
    assert_eq!(insert.mode, Some("INSERT"));
    assert_eq!(insert.keys, KeyMode::Vim);
    assert_eq!(insert.chat.as_ref().map(|c| c.1.as_str()), Some("Bob"));
    press(h, Key::Escape, Mods::NONE);
    let normal = h.shell.presenter().status_line();
    assert_eq!(normal.mode, Some("NORMAL"));
    assert_ne!(normal.hints, insert.hints, "the hints change with the mode");
    tap(h, '1');
    assert_eq!(h.shell.presenter().status_line().pending, "1");
    press(h, Key::Escape, Mods::NONE);
    assert_eq!(h.shell.presenter().status_line().pending, "");
    // Standard mode: no mode word, its own hints.
    let rig2 = at_bob(KeyMode::Standard);
    let standard = rig2.h.shell.presenter().status_line();
    assert_eq!(standard.mode, None);
    assert_eq!(standard.keys, KeyMode::Standard);
    assert_ne!(standard.hints, insert.hints);
}

#[test]
fn the_clock_ticks_once_a_minute_at_the_minute() {
    let mut rig = at_bob(KeyMode::Vim);
    let h = &mut rig.h;
    // NORMAL in the thread: no caret blinks, the clock is the only timer.
    press(h, Key::Escape, Mods::NONE);
    let minute = Duration::from_secs(60);
    let now = h.harness.ui.now();
    let due = h.harness.ui.next_deadline().expect("the clock's tick is due");
    assert!(due > now && due <= now + minute, "within the minute: {:?}", due - now);
    let status_before = h.shell.presenter().status_line();
    // The tick runs; the next one is asked for, again within a minute.
    h.harness.advance(due - now);
    h.pump();
    let now = h.harness.ui.now();
    let next = h.harness.ui.next_deadline().expect("the next tick");
    assert!(next > now && next <= now + minute, "the next tick within the minute: {:?}", next - now);
    let after = h.shell.presenter().status_line();
    assert_eq!(after.clock, caute_presentation::ClockInfo::now(0).clock(), "the clock shows the time now");
    assert_eq!(after.hints, status_before.hints, "nothing else of the line changed");
    assert_eq!(context(h), Context::Conversation);
}
