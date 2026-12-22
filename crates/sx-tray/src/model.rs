//! The tray menu as data: both backends show the same items.

use crate::{TrayEvent, TrayState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Normal,
    Separator,
    /// A check item, with whether it is checked.
    Check(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    /// Stable for the item's meaning (dbusmenu ids must not be reused for another thing).
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub kind: ItemKind,
    /// What choosing it does; `None` for a line that only informs.
    pub action: Option<TrayEvent>,
}

pub const ITEM_WINDOW: i32 = 1;
pub const ITEM_UNREAD: i32 = 2;
pub const ITEM_SEPARATOR_1: i32 = 3;
pub const ITEM_CLOSE_TO_TRAY: i32 = 4;
pub const ITEM_SEPARATOR_2: i32 = 5;
pub const ITEM_QUIT: i32 = 6;

fn item(id: i32, label: impl Into<String>, action: Option<TrayEvent>) -> MenuItem {
    MenuItem { id, label: label.into(), enabled: action.is_some(), kind: ItemKind::Normal, action }
}

fn separator(id: i32) -> MenuItem {
    MenuItem { id, label: String::new(), enabled: true, kind: ItemKind::Separator, action: None }
}

/// The menu for the state: show or hide the window, how many unread items
/// there are (a line that cannot be chosen), whether closing the window
/// keeps the program in the tray, quit.
pub fn menu(state: &TrayState) -> Vec<MenuItem> {
    let window = if state.window_visible {
        item(ITEM_WINDOW, "Hide window", Some(TrayEvent::HideWindow))
    } else {
        item(ITEM_WINDOW, "Show window", Some(TrayEvent::ShowWindow))
    };
    let unread = match state.unread {
        0 => "No unread messages".to_owned(),
        1 => "1 unread message".to_owned(),
        n => format!("{n} unread messages"),
    };
    let close = MenuItem {
        id: ITEM_CLOSE_TO_TRAY,
        label: "Keep running in tray when closed".to_owned(),
        enabled: true,
        kind: ItemKind::Check(state.close_to_tray),
        action: Some(TrayEvent::ToggleCloseToTray),
    };
    vec![
        window,
        item(ITEM_UNREAD, unread, None),
        separator(ITEM_SEPARATOR_1),
        close,
        separator(ITEM_SEPARATOR_2),
        item(ITEM_QUIT, "Quit", Some(TrayEvent::Quit)),
    ]
}

/// The event of the item with this id, if it can be chosen.
pub fn action_of(state: &TrayState, id: i32) -> Option<TrayEvent> {
    menu(state).into_iter().find(|item| item.id == id && item.enabled).and_then(|item| item.action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_follows_the_state() {
        let mut state = TrayState::default();
        let items = menu(&state);
        assert_eq!(items[0].label, "Show window");
        assert_eq!(items[1].label, "No unread messages");
        assert!(!items[1].enabled);
        assert_eq!(items[3].kind, ItemKind::Check(false));
        state.window_visible = true;
        state.unread = 5;
        state.close_to_tray = true;
        let items = menu(&state);
        assert_eq!(items[0].label, "Hide window");
        assert_eq!(items[1].label, "5 unread messages");
        assert_eq!(items[3].kind, ItemKind::Check(true));
        state.unread = 1;
        assert_eq!(menu(&state)[1].label, "1 unread message");
    }

    #[test]
    fn ids_are_unique_and_map_to_actions() {
        let state = TrayState { window_visible: true, ..TrayState::default() };
        let items = menu(&state);
        let mut ids: Vec<i32> = items.iter().map(|item| item.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), items.len());
        assert_eq!(action_of(&state, ITEM_WINDOW), Some(TrayEvent::HideWindow));
        assert_eq!(action_of(&state, ITEM_QUIT), Some(TrayEvent::Quit));
        assert_eq!(action_of(&state, ITEM_UNREAD), None, "an informing line does nothing");
        assert_eq!(action_of(&state, ITEM_SEPARATOR_1), None);
        assert_eq!(action_of(&state, 99), None);
        assert_eq!(action_of(&state, ITEM_CLOSE_TO_TRAY), Some(TrayEvent::ToggleCloseToTray));
    }
}
