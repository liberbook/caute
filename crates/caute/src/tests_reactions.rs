//! Who reacted (R5): the names beside a reaction the pointer rests on, in
//! both styles, and the key for the sheet. Driven headlessly.

use super::*;
use caute_domain::MessageId;
use caute_presentation::modal::SheetKind;
use caute_presentation::{AppearanceIntent, Intent, KeyMode, MessageAction, UiStyle};
use caute_ui::PointerButton;

const REST: Duration = Duration::from_millis(400);
const STYLES: [UiStyle; 2] = [UiStyle::Normal, UiStyle::Minimal];

/// A chat whose newest message has the reaction 👍 `count` times; and it.
fn reacted(style: UiStyle, chat: ChatRef, count: u32, mine: bool) -> (Rig, MessageId) {
    let mut rig = rig();
    rig.h.shell.message(Msg::Do(Intent::Appearance(AppearanceIntent::SetStyle(style))), &mut rig.h.harness.ui);
    rig.h.idle();
    let message = rig.backend.messages(chat).last().expect("a message").id;
    rig.backend.set_reaction(chat, message, "👍", count, mine).unwrap();
    open_chat(&mut rig.h, chat);
    wait_until(&mut rig.h, |h| shown_reaction(h, message).is_some());
    (rig, message)
}

/// The count of the first reaction and whether it has the user's.
fn shown_reaction(h: &Headless, id: MessageId) -> Option<(u32, bool)> {
    h.shell.presenter().conversation()?.rows.iter().find_map(|row| match row {
        Row::Message(message) if message.id == id => message.reactions.first().map(|chip| (chip.count, chip.mine)),
        _ => None,
    })
}

fn chip(h: &mut Headless, words: &str) -> (i32, i32) {
    center(h.harness.ui.find_text(words).expect("the reaction is shown"))
}

/// The pointer stays at a point for the time it takes.
fn rest(h: &mut Headless, at: (i32, i32)) {
    h.harness.pointer_move(at.0, at.1);
    h.harness.advance(REST);
    h.idle();
}

fn tip(h: &Headless) -> Option<String> {
    h.harness.ui.tip().map(|(words, _)| words.to_owned())
}

#[test]
fn resting_on_a_reaction_shows_the_names_and_leaving_hides_them() {
    for style in STYLES {
        let (mut rig, _) = reacted(style, ids::RUST, 3, true);
        let at = chip(&mut rig.h, "👍 3");
        rig.h.harness.pointer_move(at.0, at.1);
        rig.h.harness.advance(REST - Duration::from_millis(1));
        rig.h.idle();
        assert_eq!((tip(&rig.h), rig.backend.reactors_asked()), (None, 0), "{style:?}: passing over asks nothing");
        rest(&mut rig.h, at);
        assert_eq!(tip(&rig.h).as_deref(), Some("👍 carol, bob, You"), "{style:?}");
        rig.h.harness.pointer_move(5, 5);
        rig.h.idle();
        assert_eq!(tip(&rig.h), None, "{style:?}");
        rest(&mut rig.h, at);
        assert_eq!(tip(&rig.h).as_deref(), Some("👍 carol, bob, You"), "{style:?}");
        assert_eq!(rig.backend.reactors_asked(), 1, "{style:?}: remembered");
    }
}

#[test]
fn names_that_come_after_the_pointer_left_are_not_shown() {
    for style in STYLES {
        let (mut rig, _) = reacted(style, ids::RUST, 2, false);
        let at = chip(&mut rig.h, "👍 2");
        let (go, wait) = std::sync::mpsc::channel::<()>();
        rig.app.run(move |_| {
            let _ = wait.recv();
            Ok(())
        });
        rig.h.harness.pointer_move(at.0, at.1);
        rig.h.harness.advance(REST);
        // The question is asked and the window goes on without the answer.
        rig.h.pump();
        assert_eq!(tip(&rig.h), None, "{style:?}");
        rig.h.harness.pointer_move(5, 5);
        drop(go);
        rig.h.idle();
        assert_eq!((tip(&rig.h), rig.backend.reactors_asked()), (None, 1), "{style:?}");
    }
}

#[test]
fn a_click_on_a_reaction_still_adds_and_takes_back_the_users_own() {
    for style in STYLES {
        let (mut rig, message) = reacted(style, ids::RUST, 2, false);
        let at = chip(&mut rig.h, "👍 2");
        rest(&mut rig.h, at);
        assert_eq!(tip(&rig.h).as_deref(), Some("👍 carol, bob"), "{style:?}");
        rig.h.click(at.0, at.1);
        assert_eq!(tip(&rig.h), None, "{style:?}: a click takes the names away");
        wait_until(&mut rig.h, |h| shown_reaction(h, message) == Some((3, true)));
        // Elsewhere and back: the names of now.
        rig.h.harness.pointer_move(5, 5);
        let at = chip(&mut rig.h, "👍 3");
        rest(&mut rig.h, at);
        assert_eq!(tip(&rig.h).as_deref(), Some("👍 carol, bob, You"), "{style:?}");
        rig.h.click(at.0, at.1);
        wait_until(&mut rig.h, |h| shown_reaction(h, message) == Some((2, false)));
    }
}

#[test]
fn a_key_and_the_wheel_take_the_names_away_and_scrolling_asks_nothing() {
    for style in STYLES {
        let (mut rig, _) = reacted(style, ids::RUST, 2, false);
        let at = chip(&mut rig.h, "👍 2");
        rest(&mut rig.h, at);
        assert!(tip(&rig.h).is_some());
        // Also a key the shell keeps from the widgets.
        press(&mut rig.h, Key::Escape, Mods::NONE);
        assert_eq!(tip(&rig.h), None, "{style:?}");
        rig.h.harness.pointer_move(5, 5);
        let at = chip(&mut rig.h, "👍 2");
        rest(&mut rig.h, at);
        assert!(tip(&rig.h).is_some());
        for _ in 0..5 {
            rig.h.wheel(at.0, at.1, -40.0);
            rig.h.harness.render();
            rig.h.idle();
            assert_eq!(tip(&rig.h), None, "{style:?}");
        }
        assert_eq!(rig.backend.reactors_asked(), 1, "{style:?}");
    }
}

#[test]
fn nothing_under_a_menu_or_a_sheet_is_rested_on() {
    for style in STYLES {
        let (mut rig, message) = reacted(style, ids::RUST, 2, false);
        let at = chip(&mut rig.h, "👍 2");
        for open in [Intent::ShowMessageMenu, Intent::Message(MessageAction::WhoReacted)] {
            rest(&mut rig.h, at);
            assert!(tip(&rig.h).is_some());
            for intent in [Intent::SelectMessage(message), open] {
                rig.h.shell.message(Msg::Do(intent), &mut rig.h.harness.ui);
            }
            rig.h.idle();
            assert_eq!(rig.h.harness.ui.layer_count(), 1);
            assert_eq!(tip(&rig.h), None, "{style:?}");
            let asked = rig.backend.reactors_asked();
            // Beside the layer, and wherever the chip is under it.
            rig.h.harness.pointer_move(5, 5);
            rest(&mut rig.h, at);
            rig.h.harness.advance(REST * 2);
            rig.h.idle();
            assert_eq!((tip(&rig.h), rig.backend.reactors_asked()), (None, asked), "{style:?}");
            press(&mut rig.h, Key::Escape, Mods::NONE);
            assert_eq!(rig.h.harness.ui.layer_count(), 0);
            rig.h.harness.pointer_move(5, 5);
        }
    }
}

#[test]
fn a_right_click_opens_the_menu_of_the_message_and_not_of_the_names() {
    let (mut rig, _) = reacted(UiStyle::Normal, ids::RUST, 2, false);
    let at = chip(&mut rig.h, "👍 2");
    rest(&mut rig.h, at);
    rig.h.harness.press_with(at.0, at.1, PointerButton::Right, Mods::NONE, 1);
    rig.h.pump();
    rig.h.idle();
    assert_eq!(tip(&rig.h), None);
    assert!(matches!(rig.h.shell.presenter().modals(), [Modal::Menu(_)]));
}

#[test]
fn a_reaction_that_changes_under_the_pointer_is_told_anew() {
    for style in STYLES {
        let (mut rig, message) = reacted(style, ids::RUST, 2, false);
        let at = chip(&mut rig.h, "👍 2");
        rest(&mut rig.h, at);
        rig.backend.set_reaction(ids::RUST, message, "👍", 3, false).unwrap();
        wait_until(&mut rig.h, |h| shown_reaction(h, message) == Some((3, false)));
        assert_ne!(tip(&rig.h).as_deref(), Some("👍 carol, bob"), "{style:?}: names of another count");
        rig.h.harness.advance(REST);
        rig.h.idle();
        assert_eq!(tip(&rig.h).as_deref(), Some("👍 carol, bob, erin"), "{style:?}");
    }
}

#[test]
fn a_direct_chat_asks_nothing() {
    for style in STYLES {
        let (mut rig, _) = reacted(style, ids::BOB, 2, true);
        let at = chip(&mut rig.h, "👍 2");
        rest(&mut rig.h, at);
        assert_eq!(tip(&rig.h).as_deref(), Some("👍 Bob, You"), "{style:?}");
        assert_eq!(rig.backend.reactors_asked(), 0);
    }
}

#[test]
fn one_key_on_a_message_opens_the_sheet_in_both_key_modes() {
    for mode in [KeyMode::Standard, KeyMode::Vim] {
        for chat in [ids::RUST, ids::BOB] {
            let (mut rig, message) = reacted(UiStyle::Minimal, chat, 2, true);
            for intent in [Intent::Appearance(AppearanceIntent::SetKeyMode(mode)), Intent::SelectMessage(message)] {
                rig.h.shell.message(Msg::Do(intent), &mut rig.h.harness.ui);
                rig.h.idle();
            }
            press(&mut rig.h, Key::Char('r'), Mods::SHIFT);
            let Some(Modal::Sheet(sheet)) = rig.h.shell.presenter().modals().last() else { panic!("{mode:?} {chat:?}: no sheet") };
            assert!(matches!(sheet.kind, SheetKind::Reactors { reactions: Some(_), .. }));
            assert_eq!(sheet.lines.last(), Some(&SheetLine::Text("You".into())));
        }
    }
}

/// The pictures of this feature, with the system's fonts:
/// `CAUTE_SHOTS=<folder> cargo test ... -- --ignored reaction_screenshots`.
#[test]
#[ignore = "writes screenshots"]
fn reaction_screenshots() {
    let folder = PathBuf::from(std::env::var("CAUTE_SHOTS").expect("CAUTE_SHOTS names the folder"));
    for (style, name) in [(UiStyle::Normal, "normal"), (UiStyle::Minimal, "minimal")] {
        for (dark, colours) in [(false, "light"), (true, "dark")] {
            let backend = FakeBackend::seeded();
            let message = backend.messages(ids::RUST).last().unwrap().id;
            backend.set_reaction(ids::RUST, message, "👍", 4, true).unwrap();
            let app = App::new(backend.ports());
            let options = Options { divider: 320.0, dark, style: Some(style), ..Options::default() };
            let theme = if dark { Theme::dark() } else { Theme::light() };
            let h = Headless::new(Arc::clone(&app), options, (1000, 640), theme, Rc::new(caute_ui::draw::FontSet::system()));
            let mut rig = Rig { backend, app, h };
            wait_until(&mut rig.h, |h| h.shell.presenter().screen() == Screen::Main);
            open_chat(&mut rig.h, ids::RUST);
            wait_until(&mut rig.h, |h| shown_reaction(h, message).is_some());
            let at = chip(&mut rig.h, "👍 4");
            rest(&mut rig.h, at);
            assert!(tip(&rig.h).is_some());
            rig.h.harness.render();
            rig.h.save_png(&folder.join(format!("who-reacted-{name}-{colours}.png"))).expect("saved");
        }
    }
}
