//! What a code review found in the window front end: each test failed on
//! the code of that time. Driven headlessly, as the tests beside it.

use super::*;
use sx_presentation::modal::Menu;
use sx_presentation::{Intent, SettingsIntent, SettingsPage};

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
