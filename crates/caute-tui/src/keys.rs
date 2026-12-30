//! Which key means what. The presenter says what has the focus
//! ([`Context`]); this table turns a key press there into an intent.

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use caute_presentation::{Context, Focus, Intent, MessageAction, ScriptIntent, TextEdit};

/// What a key press asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    Do(Intent),
    /// Details of the chat under the cursor of the chat list.
    SelectedChatInfo,
    /// Receive the selected message's file, or open it when it is here.
    FileKey,
    /// Draw everything again (after another program wrote on the terminal).
    Redraw,
    /// Scroll the help text by this many lines.
    HelpScroll(i32),
    Nothing,
}

use KeyAction::{Do, Nothing};

fn edit(edit: TextEdit) -> KeyAction {
    Do(Intent::Edit(edit))
}

fn message(action: MessageAction) -> KeyAction {
    Do(Intent::Message(action))
}

/// Keys that mean the same everywhere.
fn global(key: KeyEvent, context: Context) -> Option<KeyAction> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let main = !matches!(
        context,
        Context::Unlock | Context::UpgradeQuestion | Context::Failed | Context::FirstProfile | Context::Stopped
    );
    Some(match key.code {
        KeyCode::Char('c' | 'q') if ctrl => Do(Intent::Quit),
        KeyCode::Char('l') if ctrl => KeyAction::Redraw,
        KeyCode::F(1) if main => Do(Intent::ShowHelp),
        KeyCode::F(10) if main => Do(Intent::ShowMainMenu),
        // The user's own scripts, for the message being written.
        KeyCode::F(9) if matches!(context, Context::ChatList | Context::Conversation | Context::Composer) => {
            Do(Intent::Scripts(ScriptIntent::ShowList))
        }
        KeyCode::F(2) if main && context != Context::Stopped => Do(Intent::ShowSettings),
        KeyCode::Char('n') if ctrl && main => Do(Intent::ShowNewChat),
        KeyCode::Char('p') if ctrl && main => Do(Intent::ShowProfiles),
        KeyCode::Char('f') if ctrl && main => Do(Intent::StartChatSearch),
        KeyCode::Char('k') if ctrl && main => Do(Intent::StartListSearch),
        KeyCode::Char('g') if ctrl && main => Do(Intent::ShowChatInfo(None)),
        // Attaching works from every pane of an open chat, not only while writing.
        KeyCode::Char('o') if ctrl && matches!(context, Context::ChatList | Context::Conversation | Context::Composer) => {
            Do(Intent::ShowAttach)
        }
        KeyCode::Esc => Do(Intent::Back),
        // The browser has one field; Tab offers the other way to name a file.
        KeyCode::Tab if context == Context::Files => Do(Intent::ShowPathForm),
        KeyCode::Tab => Do(Intent::FocusNext),
        KeyCode::BackTab => Do(Intent::FocusPrev),
        KeyCode::PageUp => Do(Intent::PageUp),
        KeyCode::PageDown => Do(Intent::PageDown),
        _ => return None,
    })
}

/// Keys of a text field.
fn text(key: KeyEvent, context: Context) -> KeyAction {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let composer = context == Context::Composer;
    let files = context == Context::Files;
    match key.code {
        KeyCode::Char('t') if files && ctrl => Do(Intent::ToggleHiddenFiles),
        KeyCode::Char('h') if files && alt => Do(Intent::ToggleHiddenFiles),
        KeyCode::Up if files && alt => Do(Intent::BrowseParent),
        KeyCode::Home if files => Do(Intent::Top),
        KeyCode::End if files => Do(Intent::Bottom),
        // A line break in the message; Enter alone sends.
        KeyCode::Enter if composer && (alt || shift) => edit(TextEdit::Newline),
        KeyCode::Char('j') if composer && ctrl => edit(TextEdit::Newline),
        KeyCode::Enter => Do(Intent::Activate),
        KeyCode::Char('t') if composer && ctrl => Do(Intent::ShowTimerMenu),
        KeyCode::Char('x') if composer && ctrl => Do(Intent::RemoveAttachment),
        KeyCode::Char('a') if ctrl => edit(TextEdit::Home),
        KeyCode::Char('e') if ctrl => edit(TextEdit::End),
        KeyCode::Char('w') if ctrl => edit(TextEdit::DeleteWordBack),
        KeyCode::Char('u') if ctrl => edit(TextEdit::DeleteToLineStart),
        KeyCode::Backspace if ctrl || alt => edit(TextEdit::DeleteWordBack),
        KeyCode::Backspace => edit(TextEdit::Backspace),
        KeyCode::Delete => edit(TextEdit::Delete),
        KeyCode::Left if ctrl || alt => edit(TextEdit::WordLeft),
        KeyCode::Right if ctrl || alt => edit(TextEdit::WordRight),
        KeyCode::Left => edit(TextEdit::Left),
        KeyCode::Right => edit(TextEdit::Right),
        KeyCode::Up => edit(TextEdit::Up),
        KeyCode::Down => edit(TextEdit::Down),
        KeyCode::Home if ctrl => Do(Intent::Top),
        KeyCode::End if ctrl => Do(Intent::Bottom),
        KeyCode::Home => edit(TextEdit::Home),
        KeyCode::End => edit(TextEdit::End),
        KeyCode::Char(c) if !ctrl && !alt => edit(TextEdit::Insert(c.to_string())),
        _ => Nothing,
    }
}

/// Movement keys of lists, menus and sheets.
fn movement(key: KeyEvent) -> Option<KeyAction> {
    Some(Do(match key.code {
        KeyCode::Up | KeyCode::Char('k') => Intent::Up,
        KeyCode::Down | KeyCode::Char('j') => Intent::Down,
        KeyCode::Home | KeyCode::Char('g') => Intent::Top,
        KeyCode::End | KeyCode::Char('G') => Intent::Bottom,
        KeyCode::Enter => Intent::Activate,
        _ => return None,
    }))
}

/// The meaning of a key press in a context.
pub fn map_key(key: KeyEvent, context: Context) -> KeyAction {
    if key.kind == KeyEventKind::Release {
        return Nothing;
    }
    if let Some(action) = global(key, context) {
        return action;
    }
    if context.takes_text() {
        return text(key, context);
    }
    let code = key.code;
    match context {
        Context::Help => match code {
            KeyCode::Up | KeyCode::Char('k') => KeyAction::HelpScroll(-1),
            KeyCode::Down | KeyCode::Char('j') => KeyAction::HelpScroll(1),
            _ => Do(Intent::Back),
        },
        Context::Stopped => match code {
            KeyCode::Enter => Do(Intent::StartChat),
            KeyCode::Char('q') => Do(Intent::Back),
            _ => Nothing,
        },
        Context::UpgradeQuestion => match code {
            KeyCode::Enter | KeyCode::Char('y' | 'Y') => Do(Intent::Activate),
            KeyCode::Char('n' | 'N' | 'q') => Do(Intent::Back),
            _ => Nothing,
        },
        Context::Failed => match code {
            KeyCode::Enter | KeyCode::Char('r') => Do(Intent::Activate),
            KeyCode::Char('q') => Do(Intent::Back),
            _ => Nothing,
        },
        // Enter presses the button that has the focus. For a dangerous
        // question that is "Cancel" until Tab or an arrow moved it; y counts
        // only once the focus is on the confirming button.
        Context::Confirm => match code {
            KeyCode::Enter => Do(Intent::Activate),
            KeyCode::Char('y' | 'Y') => Do(Intent::Answer(true)),
            KeyCode::Char('n' | 'N' | 'q') => Do(Intent::Answer(false)),
            KeyCode::Left | KeyCode::Up => Do(Intent::FocusPrev),
            KeyCode::Right | KeyCode::Down => Do(Intent::FocusNext),
            _ => Nothing,
        },
        Context::Menu => match code {
            KeyCode::Char(digit @ '1'..='9') => Do(Intent::Pick(digit as usize - '1' as usize)),
            KeyCode::Char('q') => Do(Intent::Back),
            KeyCode::Char('?') => Do(Intent::ShowHelp),
            _ => movement(key).unwrap_or(Nothing),
        },
        Context::Sheet => match code {
            KeyCode::Char('q') | KeyCode::Left => Do(Intent::Back),
            KeyCode::Char(' ') | KeyCode::Right => Do(Intent::Activate),
            KeyCode::Char('?') => Do(Intent::ShowHelp),
            _ => movement(key).unwrap_or(Nothing),
        },
        Context::ChatList => match code {
            KeyCode::Char('/') => Do(Intent::StartListSearch),
            // Plain letters here do things that are seen at once and undone
            // by the same key or by Esc. Profiles, settings and quitting
            // need Ctrl or the menu: a word typed into the wrong pane must
            // not throw the user somewhere else.
            KeyCode::Char('u') => Do(Intent::ToggleUnreadFilter),
            KeyCode::Char('f') => Do(Intent::ToggleFavoritesFilter),
            KeyCode::Char('t') => Do(Intent::CycleFilter),
            KeyCode::Char('T') => Do(Intent::ShowTagList),
            KeyCode::Char('n') => Do(Intent::ShowNewChat),
            KeyCode::Char('m') => Do(Intent::ShowChatMenu(None)),
            KeyCode::Char('i') => KeyAction::SelectedChatInfo,
            KeyCode::Char('q') => Do(Intent::ConfirmQuit),
            KeyCode::Char('?') => Do(Intent::ShowHelp),
            KeyCode::Right | KeyCode::Char('l') => Do(Intent::Focus(Focus::Conversation)),
            _ => movement(key).unwrap_or(Nothing),
        },
        Context::Conversation => match code {
            KeyCode::Char('r') => message(MessageAction::Reply),
            KeyCode::Char('R') => message(MessageAction::WhoReacted),
            KeyCode::Char('e') => message(MessageAction::Edit),
            KeyCode::Char('c') => message(MessageAction::Copy),
            KeyCode::Char('f') => message(MessageAction::Forward),
            KeyCode::Char('+') => message(MessageAction::React),
            KeyCode::Char('v') => message(MessageAction::Reveal),
            KeyCode::Char('d') | KeyCode::Delete => Do(Intent::ShowDeleteMenu),
            KeyCode::Char('i') => message(MessageAction::Info),
            KeyCode::Char('I') => Do(Intent::ShowChatInfo(None)),
            KeyCode::Char(' ') => Do(Intent::ToggleMark),
            KeyCode::Char('o') => KeyAction::FileKey,
            KeyCode::Char('s') => message(MessageAction::SaveFile),
            KeyCode::Char('x') => message(MessageAction::CancelFile),
            KeyCode::Char('Q') => message(MessageAction::ShowQuoted),
            KeyCode::Char('L') => message(MessageAction::OpenLink),
            KeyCode::Char('m') => Do(Intent::ShowMessageMenu),
            KeyCode::Char('/') => Do(Intent::StartChatSearch),
            KeyCode::Char('n') => Do(Intent::SearchNext),
            KeyCode::Char('N') => Do(Intent::SearchPrev),
            KeyCode::Char('?') => Do(Intent::ShowHelp),
            KeyCode::Left | KeyCode::Char('h') => Do(Intent::Focus(Focus::ChatList)),
            KeyCode::Char('q') => Do(Intent::Back),
            _ => movement(key).unwrap_or(Nothing),
        },
        _ => Nothing,
    }
}

/// The key list of the help layer, by section.
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Everywhere",
        &[
            ("F1  ?", "this list (? where no text is typed)"),
            ("Tab  Shift+Tab", "next / previous pane"),
            ("Esc", "close, cancel, go back"),
            ("Ctrl+N", "new chat: invite, connect, address, group"),
            ("Ctrl+P", "profiles"),
            ("Ctrl+K", "search the chat list"),
            ("Ctrl+F", "search in the open chat"),
            ("Ctrl+G", "contact or group info"),
            ("Ctrl+O", "attach a file to the message of the open chat"),
            ("F10", "main menu: also tags, settings, quit"),
            ("F2", "settings: profile, network, servers, privacy, database, console"),
            ("Ctrl+L", "redraw the screen"),
            ("Ctrl+Q  Ctrl+C", "quit"),
            ("Paste", "goes to the text field in use, else to the message being written; never read as keys"),
            ("Mouse", "optional: click to open or select, right click for the menu, wheel to scroll"),
        ],
    ),
    (
        "Chat list",
        &[
            ("↑ ↓  j k  PgUp PgDn  Home End", "move"),
            ("Enter", "open the chat (answer a request, show a pending link)"),
            ("/", "search by name"),
            ("u  f", "filter: unread / favourites"),
            ("t", "filter: contacts, groups, notes, then each tag, then all"),
            ("T", "tags (chat lists): create, delete, filter"),
            ("m", "chat menu: read, favourite, mute, tags, clear, delete, join"),
            ("i", "contact or group info"),
            ("n", "new chat"),
            ("→  l", "go to the conversation"),
            ("q", "quit, after a question (Tab, Enter)"),
        ],
    ),
    (
        "Conversation",
        &[
            ("↑ ↓  j k  PgUp PgDn", "select a message; older messages load as you go"),
            ("Home  End", "oldest loaded message / back to the newest"),
            ("Enter  m", "menu of the message (or of the marked ones); join a group you are invited to"),
            ("r  e  c", "reply / edit / copy text"),
            ("f  +  R", "forward / react / who reacted"),
            ("d  Del", "delete: for me, for everyone, moderate - always asks"),
            ("Space", "mark for multi-select, then f, c or d"),
            ("o  s  x", "file: receive or open / save as / stop the transfer"),
            ("Q  L", "go to the quoted message / open a link (choose, when there are several)"),
            ("v", "show or hide hidden text"),
            ("Esc", "back to the newest message and to writing"),
            ("i  I", "message info / chat info"),
            ("/  n  N", "search in chat, older match, newer match"),
            ("←  h", "go to the chat list"),
        ],
    ),
    (
        "Writing",
        &[
            ("Enter", "send (save an edit, forward)"),
            ("Alt+Enter  Ctrl+J", "new line"),
            ("↑ on the first line", "go to the messages"),
            ("@name  Tab", "mention a group member"),
            ("Ctrl+O  Ctrl+X", "attach a file (file browser) / remove the attachment"),
            ("Ctrl+T", "disappearing-message timer"),
            ("F9", "run one of your scripts on the message; Esc stops it, F9 again can undo it"),
            ("Ctrl+A Ctrl+E", "start / end of line"),
            ("Ctrl+W  Ctrl+U", "delete word / delete to line start"),
            ("Ctrl+← Ctrl+→", "previous / next word"),
        ],
    ),
    (
        "Menus and dialogs",
        &[
            ("↑ ↓  Enter", "choose"),
            ("1-9", "pick a menu item by number"),
            ("Tab or ← →, then Enter", "agree to a question that deletes something (Enter alone cancels)"),
            ("n  Esc", "cancel a question"),
            ("Tab  ↑ ↓", "move between fields of a form"),
            ("type in a filled field", "replaces the suggestion; an arrow key keeps it for editing"),
            ("type", "narrow a picker (forward, add member)"),
        ],
    ),
    (
        "File browser",
        &[
            ("↑ ↓  PgUp PgDn  Home End", "move"),
            ("Enter  →", "open the folder; Enter chooses the file or \"save here\""),
            ("Backspace  ←", "the folder above (while nothing is typed)"),
            ("type", "narrow the entries; Esc clears"),
            ("Ctrl+T", "show or hide hidden files"),
            ("Tab", "type a path instead"),
            ("Paste", "a pasted folder is opened, a pasted file is attached"),
        ],
    ),
];

/// A few keys worth showing in the status line for a context.
pub fn hint(context: Context) -> &'static str {
    match context {
        Context::ChatList => "Enter open · / search · n new · m menu · ? help",
        Context::Files => "Enter choose · ← up · type to filter · Tab path · Ctrl+T hidden",
        Context::ListSearch => "type to filter · Enter open · Esc clear",
        Context::Conversation => "Enter menu · r reply · Space mark · / search · ? help",
        Context::ChatSearch => "Enter search · Esc close",
        Context::Composer => "Enter send · Alt+Enter line · ↑ messages · F1 help",
        Context::Menu => "↑↓ Enter choose · Esc close",
        Context::Confirm => "Tab switch · Enter choose · Esc cancel",
        Context::Form => "Enter next/submit · Esc cancel",
        Context::Sheet | Context::SheetSearch => "↑↓ Enter choose · Esc close",
        Context::Help => "↑↓ scroll · any other key closes",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn plain(code: KeyCode) -> KeyEvent {
        press(code, KeyModifiers::NONE)
    }

    #[test]
    fn letters_are_text_where_text_is_typed_and_commands_elsewhere() {
        let r = plain(KeyCode::Char('r'));
        assert_eq!(map_key(r, Context::Composer), Do(Intent::Edit(TextEdit::Insert("r".into()))));
        assert_eq!(map_key(r, Context::Conversation), Do(Intent::Message(MessageAction::Reply)));
        assert_eq!(map_key(plain(KeyCode::Char('?')), Context::ListSearch), edit(TextEdit::Insert("?".into())));
        assert_eq!(map_key(plain(KeyCode::Char('?')), Context::ChatList), Do(Intent::ShowHelp));
        assert_eq!(map_key(plain(KeyCode::Char('q')), Context::Unlock), edit(TextEdit::Insert("q".into())));
    }

    #[test]
    fn f9_lists_the_scripts_where_a_message_can_be_written() {
        let list = Do(Intent::Scripts(ScriptIntent::ShowList));
        for context in [Context::Composer, Context::Conversation, Context::ChatList] {
            assert_eq!(map_key(plain(KeyCode::F(9)), context), list);
        }
        for context in [Context::Unlock, Context::Menu, Context::Sheet] {
            assert_ne!(map_key(plain(KeyCode::F(9)), context), list);
        }
    }

    #[test]
    fn enter_sends_and_alt_enter_breaks_the_line() {
        assert_eq!(map_key(plain(KeyCode::Enter), Context::Composer), Do(Intent::Activate));
        assert_eq!(map_key(press(KeyCode::Enter, KeyModifiers::ALT), Context::Composer), edit(TextEdit::Newline));
        assert_eq!(map_key(press(KeyCode::Char('j'), KeyModifiers::CONTROL), Context::Composer), edit(TextEdit::Newline));
        assert_eq!(map_key(press(KeyCode::Enter, KeyModifiers::ALT), Context::Form), Do(Intent::Activate));
    }

    #[test]
    fn quitting_and_help_work_everywhere() {
        for context in [Context::Unlock, Context::Composer, Context::Menu, Context::Help, Context::ChatList] {
            assert_eq!(map_key(press(KeyCode::Char('q'), KeyModifiers::CONTROL), context), Do(Intent::Quit));
            assert_eq!(map_key(plain(KeyCode::Esc), context), Do(Intent::Back));
        }
        assert_eq!(map_key(plain(KeyCode::F(1)), Context::Composer), Do(Intent::ShowHelp));
        assert_eq!(map_key(plain(KeyCode::F(1)), Context::Unlock), Nothing, "no layers before the chat runs");
    }

    #[test]
    fn menus_take_digits_and_questions_take_y_and_n() {
        assert_eq!(map_key(plain(KeyCode::Char('3')), Context::Menu), Do(Intent::Pick(2)));
        assert_eq!(map_key(plain(KeyCode::Char('y')), Context::Confirm), Do(Intent::Answer(true)));
        assert_eq!(map_key(plain(KeyCode::Right), Context::Confirm), Do(Intent::FocusNext));
        assert_eq!(map_key(plain(KeyCode::Char('n')), Context::UpgradeQuestion), Do(Intent::Back));
        assert_eq!(map_key(plain(KeyCode::Down), Context::Help), KeyAction::HelpScroll(1));
    }

    #[test]
    fn plain_letters_do_nothing_that_surprises() {
        // A word typed into the chat list: nothing quits, switches profile or opens settings.
        for c in "abcdeghjkloprsvwxyz".chars() {
            let action = map_key(plain(KeyCode::Char(c)), Context::ChatList);
            assert!(
                !matches!(action, Do(Intent::Quit | Intent::ShowProfiles | Intent::ShowSettings)),
                "{c} must not {action:?}"
            );
        }
        assert_eq!(map_key(plain(KeyCode::Char('q')), Context::ChatList), Do(Intent::ConfirmQuit));
        assert_eq!(map_key(plain(KeyCode::Char('t')), Context::ChatList), Do(Intent::CycleFilter));
        // The same letters in the browser only narrow the entries.
        assert_eq!(map_key(plain(KeyCode::Char('q')), Context::Files), edit(TextEdit::Insert("q".into())));
        assert_eq!(map_key(plain(KeyCode::Tab), Context::Files), Do(Intent::ShowPathForm));
        assert_eq!(map_key(press(KeyCode::Char('t'), KeyModifiers::CONTROL), Context::Files), Do(Intent::ToggleHiddenFiles));
        assert_eq!(map_key(plain(KeyCode::Home), Context::Files), Do(Intent::Top));
    }

    #[test]
    fn every_help_entry_has_words() {
        assert!(HELP.iter().all(|(section, keys)| !section.is_empty() && keys.iter().all(|(k, d)| !k.is_empty() && !d.is_empty())));
    }
}
