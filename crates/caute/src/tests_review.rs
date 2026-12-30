//! What a code review found in the window front end: each test failed on
//! the code of that time. Driven headlessly, as the tests beside it.

use super::*;
use caute_presentation::modal::Menu;
use caute_presentation::{Intent, SettingsIntent, SettingsPage};

/// Asks for something the way a button does.
fn ask(h: &mut Headless, intent: Intent) {
    h.shell.message(Msg::Do(intent), &mut h.harness.ui);
    h.idle();
}

fn top_menu(h: &Headless) -> Option<&Menu> {
    match h.shell.presenter().modals().last() {
        Some(Modal::Menu(menu)) => Some(menu),
        _ => None,
    }
}

/// Clicks beside everything, and waits for nothing: the next click comes
/// before anything else happens.
fn click_beside(h: &mut Headless) {
    h.click(3, 3);
}

/// Where the first line of the top sheet that can be chosen is.
fn first_line(h: &mut Headless) -> (i32, i32) {
    let depth = h.shell.presenter().modals().iter().rposition(|modal| matches!(modal, Modal::Sheet(_))).expect("a sheet");
    let Modal::Sheet(sheet) = &h.shell.presenter().modals()[depth] else { unreachable!() };
    let index = sheet.lines.iter().position(SheetLine::is_selectable).expect("a line to choose");
    center(rect::<Pressable<Msg>>(h, LayerIds::at(depth).line(index)))
}

/// A menu entry clicked with the mouse.
fn click_menu(h: &mut Headless, label: &str) {
    let menu = h.harness.ui.top_layer_rect().expect("a menu");
    let items = top_menu(h).expect("a menu").items.clone();
    let index = items.iter().position(|item| item.label.starts_with(label)).expect("the entry");
    // The entries fill the menu, all of one height, inside a small margin.
    let height = (menu.h - 10) / items.len() as i32;
    h.click(menu.x + 20, menu.y + 5 + height * index as i32 + height / 2);
    h.idle();
}

// ---------------------------------------------------------------- menus left by a click beside them

// review F1
#[test]
fn a_menu_left_by_a_click_beside_it_never_runs_an_entry() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::Char('p'), Mods::CTRL);
    let line = first_line(h);
    ask(h, Intent::ConfirmDeleteProfile(ids::WORK));
    let agree = h.harness.ui.find_text("Delete profile…").expect("the button");
    h.click(center(agree).0, center(agree).1);
    h.idle();
    assert_eq!(top_menu(h).map(|menu| menu.title.as_str()), Some("Delete chat profile for"));
    click_beside(h);
    h.click(line.0, line.1);
    h.idle();
    assert_eq!(rig.backend.deleted_profiles(), Vec::new(), "nothing was deleted");
    // The click did what the line under the pointer says.
    assert_eq!(top_menu(h).map(|menu| menu.title.clone()), Some("alice (Alice Liddell)".to_owned()));
}

/// The "Use private routing…" line of the network page: what it says is set.
fn private_routing(h: &Headless) -> String {
    let Some(Modal::Sheet(sheet)) = h.shell.presenter().modals().first() else { panic!("the network page") };
    let line = sheet.lines.iter().find_map(|line| match line {
        SheetLine::Action { label, hint, .. } if label.starts_with("Use private routing") => Some(hint.clone()),
        _ => None,
    });
    line.expect("the line")
}

// review F1
#[test]
fn a_click_on_a_switch_after_leaving_a_menu_changes_only_the_switch() {
    let mut rig = rig();
    let h = &mut rig.h;
    ask(h, Intent::Settings(SettingsIntent::Show(SettingsPage::Network)));
    let before = private_routing(h);
    // The switch is line 3 of the page; entry 3 of the menu is "never".
    let switch = center(rect::<Pressable<Msg>>(h, LayerIds::at(0).line(3)));
    ask(h, Intent::Settings(SettingsIntent::ShowPrivateRoutingMenu));
    assert!(top_menu(h).is_some_and(|menu| menu.items[3].label == "never"), "{:?}", top_menu(h));
    click_beside(h);
    h.click(switch.0, switch.1);
    h.idle();
    assert!(top_menu(h).is_none());
    assert_eq!(private_routing(h), before);
}

// review F1
#[test]
fn a_menu_left_by_a_click_beside_it_does_not_come_back_under_the_close_question() {
    let mut rig = rig();
    let h = &mut rig.h;
    open_chat(h, ids::CAROL);
    open_message_menu(h);
    click_beside(h);
    h.shell.ask_on_close(&mut h.harness.ui);
    assert_eq!(h.shell.presenter().modals().len(), 1);
    assert_eq!(h.harness.ui.layer_count(), 1);
}

// review F1
#[test]
fn two_menus_left_one_after_the_other_are_both_gone() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::Char('p'), Mods::CTRL);
    let line = first_line(h);
    ask(h, Intent::ShowProfileMenu(ids::WORK));
    h.shell.ask_on_close(&mut h.harness.ui);
    assert_eq!(h.harness.ui.layer_count(), 3);
    click_beside(h);
    click_beside(h);
    assert_eq!(h.harness.ui.layer_count(), 1);
    h.click(line.0, line.1);
    h.idle();
    assert_eq!(top_menu(h).map(|menu| menu.title.clone()), Some("alice (Alice Liddell)".to_owned()));
    assert_eq!(h.harness.ui.layer_count(), 2);
}

#[test]
fn a_menu_entry_and_a_question_still_answer_a_click() {
    let mut rig = rig();
    let h = &mut rig.h;
    press(h, Key::Char('p'), Mods::CTRL);
    h.shell.ask_on_close(&mut h.harness.ui);
    click_menu(h, "☑");
    assert_eq!(top_menu(h).map(|menu| menu.items[2].label.starts_with('☐')), Some(true), "{:?}", top_menu(h));
    click_beside(h);
    ask(h, Intent::ConfirmDeleteProfile(ids::WORK));
    let cancel = h.harness.ui.find_text("Cancel").expect("the button");
    h.click(center(cancel).0, center(cancel).1);
    h.idle();
    assert!(matches!(h.shell.presenter().modals(), [Modal::Sheet(_)]), "{:?}", h.shell.presenter().modals());
}

// ---------------------------------------------------------------- the view stays where the user reads

fn visible(h: &mut Headless) -> std::ops::Range<usize> {
    h.harness.ui.layout_now();
    h.harness.ui.read::<List, _>(msg::MESSAGES, |list| list.visible_rows()).expect("the conversation")
}

fn unread(h: &Headless, chat: ChatRef) -> u32 {
    h.shell.presenter().chat_list().rows.iter().find(|row| row.chat == chat).map_or(0, |row| row.unread)
}

fn selected(h: &Headless) -> Option<usize> {
    h.shell.presenter().conversation()?.selected
}

/// Right-clicks a message near the top of the view.
fn open_upper_message_menu(h: &mut Headless) {
    let area = messages(h);
    for y in (area.y + 40..area.y + 160).step_by(4) {
        for x in [area.x + 60, area.right() - 40] {
            h.right_click(x, y);
            h.idle();
            if h.shell.presenter().context() == Context::Menu {
                return;
            }
        }
    }
    panic!("no message near the top of {area:?}");
}

/// Carol's chat open at its unread line, with unread messages below the view.
fn reading_carol(count: usize) -> Rig {
    let mut rig = rig_with_unread(count);
    open_chat(&mut rig.h, ids::CAROL);
    rig.h.idle();
    assert!(!at_bottom(&mut rig.h));
    assert!(unread(&rig.h, ids::CAROL) > 0);
    rig
}

// review F8
#[test]
fn leaving_the_menu_of_an_older_message_keeps_the_view_and_the_unread_ones() {
    for (messages, how) in [(45, "esc"), (45, "copy"), (45, "beside"), (150, "esc"), (150, "copy")] {
        let mut rig = reading_carol(messages);
        let h = &mut rig.h;
        let (before, left) = (visible(h), unread(h, ids::CAROL));
        let jump = rect::<Slot<Msg>>(h, msg::JUMP).w;
        open_upper_message_menu(h);
        match how {
            "esc" => press(h, Key::Escape, Mods::NONE),
            "copy" => click_menu(h, "Copy text"),
            _ => click_beside(h),
        }
        h.idle();
        assert!(h.shell.presenter().modals().is_empty());
        assert_eq!(visible(h), before, "{how}, {messages}");
        assert_eq!(unread(h, ids::CAROL), left, "{how}, {messages}");
        assert_eq!(selected(h), None, "{how}, {messages}: nothing stays selected");
        assert_eq!(h.shell.presenter().context(), Context::Composer, "{how}, {messages}: back to writing");
        assert_eq!(rect::<Slot<Msg>>(h, msg::JUMP).w, jump, "{how}, {messages}: the way to the end is offered as before");
    }
}

// review F8
#[test]
fn deleting_an_older_message_keeps_the_view() {
    let mut rig = reading_carol(45);
    let h = &mut rig.h;
    // From the messages, so that nothing goes back to the composer by itself.
    ask(h, Intent::Focus(Focus::Conversation));
    let left = unread(h, ids::CAROL);
    open_upper_message_menu(h);
    let (before, rows) = (visible(h), row_count(h));
    click_menu(h, "Delete for me");
    let agree = h.harness.ui.find_text("Delete for me").expect("the button");
    let title = h.harness.ui.find_text("Delete message for me?").expect("the question");
    let agree = if agree.y == title.y { rect::<Slot<Msg>>(h, LayerIds::at(0).buttons()) } else { agree };
    h.click(agree.right() - 10, center(agree).1);
    wait_until(h, |h| row_count(h) < rows);
    h.idle();
    assert_eq!(visible(h).start, before.start);
    assert_eq!(selected(h), None);
    assert!(unread(h, ids::CAROL) + 3 >= left, "nothing far below was marked read");
}

// review F8
#[test]
fn escape_from_a_selected_message_still_goes_to_the_end() {
    for keys in [caute_presentation::KeyMode::Standard, caute_presentation::KeyMode::Vim] {
        let mut rig = reading_carol(45);
        let h = &mut rig.h;
        ask(h, Intent::Appearance(caute_presentation::AppearanceIntent::SetKeyMode(keys)));
        ask(h, Intent::Focus(Focus::Conversation));
        for _ in 0..3 {
            press(h, Key::Up, Mods::NONE);
        }
        press(h, Key::PageUp, Mods::NONE);
        assert!(selected(h).is_some() && !at_bottom(h));
        press(h, Key::Escape, Mods::NONE);
        assert_eq!(selected(h), None);
        assert!(at_bottom(h), "{keys:?}");
    }
}

// review F8
#[test]
fn older_messages_coming_in_do_not_pull_the_view_to_the_selected_one() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let h = &mut rig.h;
    wheel_to_bottom(h);
    press(h, Key::Up, Mods::NONE);
    let message = selected(h).expect("a selected message");
    let (x, y) = center(messages(h));
    for _ in 0..60 {
        let before = loaded(h);
        h.harness.wheel(x, y, -150.0);
        let seen = list_pixels(h);
        h.idle();
        if loaded(h) > before {
            assert!(selected(h).expect("still selected") > message);
            assert!(!visible(h).contains(&selected(h).unwrap()));
            assert_same_picture(&list_pixels(h), &seen, "the rows on screen stayed where they were");
            return;
        }
    }
    panic!("no older messages were loaded");
}

// ---------------------------------------------------------------- typing goes where the caret is

/// The middle of the message field.
fn field_middle(h: &mut Headless) -> (i32, i32) {
    center(rect::<Field>(h, msg::COMPOSER))
}

// review shell.rs:353
#[test]
fn after_a_message_menu_is_left_by_a_click_the_first_letter_is_typed() {
    for keys in [caute_presentation::KeyMode::Standard, caute_presentation::KeyMode::Vim] {
        let mut rig = rig();
        let h = &mut rig.h;
        ask(h, Intent::Appearance(caute_presentation::AppearanceIntent::SetKeyMode(keys)));
        open_chat(h, ids::CAROL);
        h.type_text("dear ");
        let (x, y) = field_middle(h);
        open_message_menu(h);
        h.click(x, y);
        h.type_text("e");
        h.idle();
        assert_eq!(field_text(h, msg::COMPOSER), "dear e", "{keys:?}");
        assert_eq!(composer_model(h), "dear e", "{keys:?}");
        assert!(h.shell.presenter().modals().is_empty());
    }
}

// review shell.rs:477
#[test]
fn up_in_a_wrapped_message_stays_in_the_field_until_its_first_line() {
    for style in [caute_presentation::UiStyle::Normal, caute_presentation::UiStyle::Minimal] {
        let mut rig = rig();
        let h = &mut rig.h;
        ask(h, Intent::Appearance(caute_presentation::AppearanceIntent::SetStyle(style)));
        open_chat(h, ids::CAROL);
        let one_line = rect::<Field>(h, msg::COMPOSER).h;
        let text = "many words that fill the line ".repeat(8);
        h.type_text(&text);
        h.idle();
        assert!(rect::<Field>(h, msg::COMPOSER).h > one_line, "{style:?}: the text is wrapped");
        press(h, Key::Up, Mods::NONE);
        assert_eq!(h.shell.presenter().context(), Context::Composer, "{style:?}: one line up, still in the text");
        h.type_text("e");
        h.idle();
        assert_eq!(field_text(h, msg::COMPOSER).len(), text.len() + 1, "{style:?}: the letter went into the text");
        // From the first line it leaves for the messages, as before.
        for _ in 0..8 {
            press(h, Key::Up, Mods::NONE);
        }
        assert_eq!(h.shell.presenter().context(), Context::Conversation);
    }
}

// ---------------------------------------------------------------- shown is what is on screen

// review shell.rs:911
#[test]
fn a_narrow_window_showing_the_chat_list_marks_nothing_of_the_open_chat_read() {
    for style in [caute_presentation::UiStyle::Normal, caute_presentation::UiStyle::Minimal] {
        let mut rig = rig();
        ask(&mut rig.h, Intent::Appearance(caute_presentation::AppearanceIntent::SetStyle(style)));
        open_chat(&mut rig.h, ids::CAROL);
        rig.h.harness.resize(420, 700);
        ask(&mut rig.h, Intent::Focus(Focus::ChatList));
        assert_eq!(unread(&rig.h, ids::CAROL), 0);
        rig.backend.receive_text(ids::CAROL, "Are you there?").expect("received");
        wait_until(&mut rig.h, |h| h.shell.presenter().chat_list().rows.iter().any(|row| row.preview.contains("Are you there?")));
        let h = &mut rig.h;
        for _ in 0..5 {
            h.idle();
        }
        // The page keys scroll the conversation, also when it is out of sight.
        press(h, Key::PageUp, Mods::NONE);
        press(h, Key::PageDown, Mods::NONE);
        assert_eq!(unread(h, ids::CAROL), 1, "{style:?}: nobody saw it");
        ask(h, Intent::Focus(Focus::Conversation));
        wait_until(h, |h| unread(h, ids::CAROL) == 0);
    }
}

// ---------------------------------------------------------------- jumps end where they lead

/// The row of the selected message, when all of it is on screen (or it fills the screen).
fn selected_in_view(h: &mut Headless) -> Result<(), String> {
    let row = selected(h).ok_or("nothing is selected")?;
    let seen = visible(h);
    let area = messages(h);
    if !seen.contains(&row) {
        return Err(format!("row {row} is not among {seen:?}"));
    }
    let id = h.shell.presenter().conversation().and_then(|c| match &c.rows[row] {
        Row::Message(message) => Some(message.text.to_plain()),
        _ => None,
    });
    let text = h.harness.ui.find_text(id.unwrap_or_default().split(' ').next().unwrap_or_default());
    match text {
        Some(text) if text.y >= area.y && text.bottom() <= area.bottom() => Ok(()),
        other => Err(format!("row {row} of {seen:?}: its text is at {other:?} in {area:?}")),
    }
}

/// Carol wrote `count` messages of one to eight lines, each with a word of its own first.
fn rig_with_long_chat(count: usize) -> (Rig, Vec<caute_domain::MessageId>) {
    let backend = FakeBackend::seeded();
    let written: Vec<_> = (0..count)
        .map(|n| {
            let text = format!("word{n:03}x {}", "and some more text to fill a line of the bubble ".repeat(n * 7 % 11));
            backend.receive_text(ids::CAROL, text.trim_end()).expect("received").id
        })
        .collect();
    let mut rig = rig_with(backend);
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
    open_chat(&mut rig.h, ids::CAROL);
    rig.h.idle();
    (rig, written)
}

// review shell.rs:1212
#[test]
fn a_jump_to_a_message_ends_with_it_on_screen() {
    for style in [caute_presentation::UiStyle::Normal, caute_presentation::UiStyle::Minimal] {
        let (mut rig, written) = rig_with_long_chat(260);
        let h = &mut rig.h;
        ask(h, Intent::Appearance(caute_presentation::AppearanceIntent::SetStyle(style)));
        let mut missed = Vec::new();
        for step in 0..40 {
            let target = written[(step * 97 + 31) % written.len()];
            ask(h, Intent::JumpTo(target));
            wait_until(h, |h| {
                h.shell.presenter().conversation().is_some_and(|c| {
                    !c.loading && c.selected.is_some_and(|row| matches!(&c.rows[row], Row::Message(m) if m.id == target))
                })
            });
            if let Err(why) = selected_in_view(h) {
                missed.push(format!("{step}: {why}"));
            }
        }
        assert!(missed.is_empty(), "{style:?}: {} of 40 jumps ended off screen\n{}", missed.len(), missed.join("\n"));
    }
}

fn message_named(h: &Headless, word: &str) -> Option<caute_domain::MessageId> {
    let rows = h.shell.presenter().conversation()?.rows;
    rows.iter().find_map(|row| match row {
        Row::Message(message) if message.quote.is_none() && message.text.to_plain().starts_with(word) => Some(message.id),
        _ => None,
    })
}

// review shell.rs:1212
#[test]
fn a_click_on_a_quote_shows_the_quoted_message_every_time_and_one_goes_on_writing() {
    // One quoted message is on the loaded page, one far above it.
    for quoted in ["word240x", "word020x"] {
        let (mut rig, written) = rig_with_long_chat(260);
        let h = &mut rig.h;
        let number: usize = quoted[4..7].parse().unwrap();
        ask(h, Intent::JumpTo(written[number]));
        wait_until(h, |h| selected(h).is_some() && message_named(h, quoted).is_some());
        ask(h, Intent::Message(caute_presentation::MessageAction::Reply));
        h.type_text("As you said");
        press(h, Key::Enter, Mods::NONE);
        wait_until(h, |h| composer_model(h).is_empty());
        ask(h, Intent::Bottom);
        let reply = rig.backend.messages(ids::CAROL).last().expect("the reply").id;
        for time in 0..2 {
            // Back at the end, where the reply is, by the wheel or the button.
            if time > 0 && !detached(h) {
                wheel_to_bottom(h);
            } else {
                h.shell.message(Msg::JumpToEnd, &mut h.harness.ui);
                wait_until(h, |h| !detached(h) && !h.shell.presenter().conversation().is_some_and(|c| c.loading));
            }
            assert!(at_bottom(h));
            ask(h, Intent::Focus(Focus::Composer));
            h.shell.message(Msg::MessageAction(reply, caute_presentation::MessageAction::ShowQuoted), &mut h.harness.ui);
            wait_until(h, |h| selected(h).is_some_and(|row| matches!(&h.shell.presenter().conversation().unwrap().rows[row], Row::Message(m) if m.id == written[number])));
            assert_eq!(selected_in_view(h), Ok(()), "{quoted}, time {time}");
            assert_eq!(h.shell.presenter().context(), Context::Composer, "{quoted}, time {time}");
        }
    }
}

// review shell.rs:1212
#[test]
fn the_next_match_is_shown_again_when_it_is_the_only_one() {
    for keys in [caute_presentation::KeyMode::Standard, caute_presentation::KeyMode::Vim] {
        let (mut rig, _) = rig_with_long_chat(60);
        let h = &mut rig.h;
        ask(h, Intent::Appearance(caute_presentation::AppearanceIntent::SetKeyMode(keys)));
        press(h, Key::Char('f'), Mods::CTRL);
        h.type_text("word010x");
        press(h, Key::Enter, Mods::NONE);
        wait_until(h, |h| selected(h).is_some());
        assert_eq!(selected_in_view(h), Ok(()), "{keys:?}");
        wheel_to_bottom(h);
        assert!(selected_in_view(h).is_err());
        press(h, Key::F(3), Mods::NONE);
        assert_eq!(selected_in_view(h), Ok(()), "{keys:?}");
    }
}

// ---------------------------------------------------------------- a chat stopped in the official app

/// The window on data whose chat was stopped in the official app.
fn stopped_rig() -> Rig {
    let backend = FakeBackend::seeded();
    backend.ports().preferences.set(caute_application::ports::settings_keys::CLASSIC_CHAT_STOPPED, "true").expect("kept");
    let mut rig = rig_with(backend);
    wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Stopped);
    rig
}

// review keys.rs:193
#[test]
fn a_stopped_chat_is_started_with_enter_and_only_esc_or_q_quit() {
    let mut rig = stopped_rig();
    let h = &mut rig.h;
    for key in [Key::Char('x'), Key::Char(' '), Key::Down, Key::Tab, Key::PageDown, Key::F(1), Key::Char('n')] {
        press(h, key, Mods::NONE);
        assert!(!h.shell.presenter().should_quit(), "{key:?} quits");
        assert_eq!(h.shell.presenter().screen(), Screen::Stopped, "{key:?}");
    }
    press(h, Key::Enter, Mods::NONE);
    wait_until(h, |h| h.shell.presenter().screen() == Screen::Main);
    assert!(rig.backend.is_started());
    for key in [Key::Escape, Key::Char('q')] {
        let mut rig = stopped_rig();
        press(&mut rig.h, key, Mods::NONE);
        assert!(rig.h.shell.presenter().should_quit(), "{key:?}");
    }
}

// review keys.rs:193
#[test]
fn a_stopped_chat_is_started_with_the_button() {
    let mut rig = stopped_rig();
    let h = &mut rig.h;
    let button = h.harness.ui.find_text("Start chat").expect("the button");
    h.click(center(button).0, center(button).1);
    wait_until(h, |h| h.shell.presenter().screen() == Screen::Main);
    assert!(rig.backend.is_started());
}

// ---------------------------------------------------------------- the header of a chat with a long name

// review conversation.rs:59
#[test]
fn a_long_name_leaves_the_buttons_of_the_header_in_reach() {
    for (style, width) in [
        (caute_presentation::UiStyle::Normal, 1000),
        (caute_presentation::UiStyle::Normal, 420),
        (caute_presentation::UiStyle::Minimal, 1000),
        (caute_presentation::UiStyle::Minimal, 420),
    ] {
        let mut rig = rig();
        let details = caute_application::ports::GroupDetails {
            display_name: "The reading group of the long street behind the old harbour, second floor".repeat(2),
            ..Default::default()
        };
        let group = rig.app.create_group().execute(&details, false).expect("created");
        let h = &mut rig.h;
        h.harness.resize(width, 700);
        ask(h, Intent::Appearance(caute_presentation::AppearanceIntent::SetStyle(style)));
        ask(h, Intent::OpenChat(group));
        wait_until(h, |h| h.shell.presenter().conversation().is_some_and(|c| c.chat == group));
        let header = rect::<Slot<Msg>>(h, msg::HEADER);
        let y = center(header).1;
        // The chat's menu is the last thing in the header, the search beside it.
        h.click(header.right() - 28, y);
        h.idle();
        assert!(top_menu(h).is_some(), "{style:?}, {width}: the menu opens");
        press(h, Key::Escape, Mods::NONE);
        let search = if style == caute_presentation::UiStyle::Normal { 28 + 36 } else { 28 + 48 };
        h.click(header.right() - search, y);
        h.idle();
        assert_eq!(h.shell.presenter().context(), Context::ChatSearch, "{style:?}, {width}: the search opens");
        press(h, Key::Escape, Mods::NONE);
        // The name opens the info, wherever it is clicked.
        ask(h, Intent::Focus(Focus::Conversation));
        h.click(center(header).0, y);
        h.idle();
        assert!(matches!(h.shell.presenter().modals().last(), Some(Modal::Sheet(_))), "{style:?}, {width}: the info opens");
    }
}

// ---------------------------------------------------------------- another style in the same place

// review appearance.rs:42
#[test]
fn at_the_end_of_a_chat_another_style_or_key_mode_shows_the_end_too() {
    use caute_presentation::{AppearanceIntent, KeyMode, UiStyle};
    let (mut rig, _) = rig_with_long_chat(60);
    let h = &mut rig.h;
    wheel_to_bottom(h);
    for change in [
        AppearanceIntent::SetStyle(UiStyle::Minimal),
        AppearanceIntent::SetStyle(UiStyle::Normal),
        AppearanceIntent::SetKeyMode(KeyMode::Vim),
        AppearanceIntent::SetKeyMode(KeyMode::Standard),
    ] {
        ask(h, Intent::Appearance(change));
        assert!(at_bottom(h), "{change:?}");
        assert_eq!(visible(h).end, row_count(h), "{change:?}: the last message is in view");
        // And a new message is followed, as at the end.
        rig.backend.receive_text(ids::CAROL, "One more").expect("received");
        let rows = row_count(h);
        wait_until(h, |h| row_count(h) == rows + 1);
        assert!(at_bottom(h), "{change:?}: the end is followed");
    }
}

// ---------------------------------------------------------------- answers that come late

/// Keeps the worker busy until the returned end is dropped.
fn busy(rig: &Rig) -> std::sync::mpsc::Sender<()> {
    let (free, wait) = std::sync::mpsc::channel::<()>();
    rig.app.run(move |_| {
        let _ = wait.recv();
        Ok(())
    });
    free
}

// second review 1
#[test]
fn an_edit_refused_under_the_hands_of_the_typist_changes_nothing_in_the_field() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    let lovely = message_named(&rig.h, "Lovely").expect("loaded");
    rig.h.shell.message(Msg::MessageAction(lovely, caute_presentation::MessageAction::Edit), &mut rig.h.harness.ui);
    rig.h.idle();
    rig.h.type_text(" changed");
    rig.backend.fail_next(caute_application::AppError::Core("Large msg".into()));
    let free = busy(&rig);
    rig.h.key(Key::Enter, Mods::NONE);
    rig.h.type_text("see you at the ");
    drop(free);
    rig.h.idle();
    rig.h.type_text("station");
    press(&mut rig.h, Key::Enter, Mods::NONE);
    rig.h.idle();
    assert_eq!(rig.backend.messages(ids::BOB).last().unwrap().text.to_plain(), "see you at the station");
    // A click on the chat brings it back, in the widget too.
    let (x, y) = chat_row_center(&mut rig.h, ids::BOB);
    rig.h.click(x, y);
    rig.h.idle();
    assert!(field_text(&mut rig.h, msg::COMPOSER).ends_with(" changed"));
}

// second review 3
#[test]
fn the_question_about_a_link_opens_though_the_window_gave_the_field_its_focus_back() {
    let mut rig = rig();
    open_chat(&mut rig.h, ids::BOB);
    rig.backend.receive_text(ids::BOB, ids::GROUP_LINK).unwrap();
    wait_until(&mut rig.h, |h| message_named(h, ids::GROUP_LINK).is_some());
    let link = message_named(&rig.h, ids::GROUP_LINK).unwrap();
    let free = busy(&rig);
    let h = &mut rig.h;
    h.shell.message(Msg::MessageAction(link, caute_presentation::MessageAction::OpenLink), &mut h.harness.ui);
    assert_eq!(h.shell.presenter().context(), Context::Composer);
    drop(free);
    h.idle();
    assert_eq!(top_menu(h).map(|menu| menu.title.as_str()), Some("Join the group Gardening?"));
}
