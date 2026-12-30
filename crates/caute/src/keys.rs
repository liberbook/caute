//! Which key means what: the one place where key presses become intents.
//!
//! The presenter says what has the focus ([`Context`]); this table decides
//! before any widget sees the key. Keys it returns [`KeyAction::Pass`] for
//! go on to the widget with the focus (typing, clipboard, caret movement
//! in a text field; the keys of a menu or of the file chooser).
//!
//! The vocabulary is the terminal front end's, plus what a window is
//! expected to do: Enter sends and Shift+Enter breaks the line, Ctrl+C/V/X
//! belong to the text under the caret, PageUp/PageDown scroll the open
//! conversation wherever the focus is.

use caute_presentation::{Context, Focus, Intent, MessageAction, ScriptIntent, SpellingIntent, TextEdit};
use caute_ui::{Key, KeyEvent};

/// Something only this front end does: it moves pixels, not state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ViewCommand {
    /// Scroll the conversation by this part of its height.
    ScrollMessages(f32),
    /// The oldest loaded message.
    MessagesTop,
    /// Scroll the help text by this part of its height.
    ScrollHelp(f32),
    ToggleTheme,
}

/// What a key press asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyAction {
    Do(Intent),
    View(ViewCommand),
    /// Details of the chat under the cursor of the chat list.
    SelectedChatInfo,
    /// Receive the selected message's file, or open it when it is here.
    FileKey,
    /// Not ours: the widget with the focus gets it.
    Pass,
    /// Used up without effect.
    Nothing,
}

/// What the key map needs to know beyond the context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hints {
    /// A conversation is on screen.
    pub conversation: bool,
    /// The composer offers names for a mention.
    pub mention: bool,
    /// The caret of the composer is on its first line, as wrapped on screen.
    pub first_line: bool,
    /// The focused field of a form takes several lines.
    pub multiline: bool,
    /// Text of a message is selected with the mouse: Ctrl+C is its.
    pub selection: bool,
}

use KeyAction::{Do, Nothing, Pass, View};

fn message(action: MessageAction) -> KeyAction {
    Do(Intent::Message(action))
}

/// The character a key types, with its case; `None` for commands.
fn typed(key: &KeyEvent) -> Option<char> {
    if key.mods.is_command() {
        return None;
    }
    match (&key.text, key.key) {
        (Some(text), _) => text.chars().next(),
        (None, Key::Char(c)) => Some(if key.mods.shift { c.to_ascii_uppercase() } else { c }),
        _ => None,
    }
}

/// Keys that mean the same everywhere.
fn global(key: &KeyEvent, context: Context, hints: Hints) -> Option<KeyAction> {
    let mods = key.mods;
    let plain = !mods.is_command();
    let ctrl = mods.ctrl && !mods.alt && !mods.logo;
    let alt = mods.alt && !mods.ctrl && !mods.logo;
    let main = !matches!(
        context,
        Context::Unlock | Context::UpgradeQuestion | Context::Failed | Context::FirstProfile | Context::Stopped
    );
    let panes = matches!(
        context,
        Context::ChatList | Context::ListSearch | Context::Conversation | Context::ChatSearch | Context::Composer
    );
    Some(match key.key {
        Key::Char('q') if ctrl => Do(Intent::Quit),
        Key::F(8) => View(ViewCommand::ToggleTheme),
        Key::F(1) if main => Do(Intent::ShowHelp),
        Key::F(10) if main => Do(Intent::ShowMainMenu),
        Key::F(3) if panes && hints.conversation => Do(if mods.shift { Intent::SearchPrev } else { Intent::SearchNext }),
        // The usual spelling key; it works on the message being written,
        // whichever pane has the keys.
        Key::F(7) if panes && hints.conversation => {
            Do(Intent::Spelling(if mods.shift { SpellingIntent::SuggestPrevious } else { SpellingIntent::SuggestNext }))
        }
        // The user's own scripts, for the message being written.
        Key::F(9) if panes => Do(Intent::Scripts(ScriptIntent::ShowList)),
        Key::Char('n') if ctrl && main => Do(Intent::ShowNewChat),
        Key::Char('p') if ctrl && main => Do(Intent::ShowProfiles),
        Key::Char('f') if ctrl && main => Do(Intent::StartChatSearch),
        Key::Char('k') if ctrl && main => Do(Intent::StartListSearch),
        Key::Char('g') if ctrl && main => Do(Intent::ShowChatInfo(None)),
        // The visible shortcuts of the soft design, beside the keys above.
        Key::Up if alt && panes => Do(Intent::GoToChat(caute_presentation::intent::ChatJump::Previous)),
        Key::Down if alt && panes => Do(Intent::GoToChat(caute_presentation::intent::ChatJump::Next)),
        Key::Char(digit @ '1'..='9') if alt && main && panes => Do(Intent::GoToChat(caute_presentation::intent::ChatJump::Number(digit as usize - '0' as usize))),
        Key::Char('r') if ctrl && panes && hints.conversation => Do(Intent::Message(MessageAction::Reply)),
        Key::Char(',') if ctrl && main => Do(Intent::ShowSettings),
        Key::Escape => Do(Intent::Back),
        Key::Tab if context == Context::Menu => Nothing,
        Key::Tab if context == Context::Files => Pass,
        Key::Tab if plain => Do(if mods.shift { Intent::FocusPrev } else { Intent::FocusNext }),
        // In the panes the page keys belong to the conversation, whatever has the focus.
        Key::PageUp if panes && hints.conversation => View(ViewCommand::ScrollMessages(-0.9)),
        Key::PageDown if panes && hints.conversation => View(ViewCommand::ScrollMessages(0.9)),
        Key::Home if ctrl && panes && hints.conversation => View(ViewCommand::MessagesTop),
        Key::End if ctrl && panes && hints.conversation => Do(Intent::Bottom),
        Key::PageUp if context == Context::Help => View(ViewCommand::ScrollHelp(-0.9)),
        Key::PageDown if context == Context::Help => View(ViewCommand::ScrollHelp(0.9)),
        Key::PageUp | Key::PageDown if context == Context::Files => Pass,
        Key::PageUp => Do(Intent::PageUp),
        Key::PageDown => Do(Intent::PageDown),
        _ => return None,
    })
}

/// Keys where a text field has the focus: a few are commands, the rest is the field's.
fn text(key: &KeyEvent, context: Context, hints: Hints) -> KeyAction {
    let mods = key.mods;
    let ctrl = mods.ctrl && !mods.alt;
    let bare = !mods.is_command() && !mods.shift;
    match (context, key.key) {
        // The file chooser is a widget with keys of its own.
        (Context::Files, _) => Pass,
        // A line break in the message; Enter alone sends.
        (Context::Composer, Key::Enter) if mods.shift => Pass,
        (Context::Form, Key::Enter) if mods.shift && hints.multiline => Pass,
        (_, Key::Enter) => Do(Intent::Activate),
        (Context::Composer, Key::Up | Key::Down) if bare && hints.mention => {
            Do(Intent::Edit(if key.key == Key::Up { TextEdit::Up } else { TextEdit::Down }))
        }
        // Up on the first line leaves the text for the messages above it.
        (Context::Composer, Key::Up) if bare && hints.first_line => Do(Intent::Edit(TextEdit::Up)),
        (Context::Composer, Key::Char('o' | 'u')) if ctrl => Do(Intent::ShowAttach),
        (Context::Composer, Key::Char('t')) if ctrl => Do(Intent::ShowTimerMenu),
        (Context::Composer, Key::Char('x')) if ctrl && mods.shift => Do(Intent::RemoveAttachment),
        // The arrows walk the list the field narrows.
        (Context::ListSearch | Context::ChatSearch | Context::SheetSearch, Key::Up) if bare => Do(Intent::Edit(TextEdit::Up)),
        (Context::ListSearch | Context::ChatSearch | Context::SheetSearch, Key::Down) if bare => Do(Intent::Edit(TextEdit::Down)),
        (Context::Form | Context::FirstProfile, Key::Up) if bare && !hints.multiline => Do(Intent::FocusPrev),
        (Context::Form | Context::FirstProfile, Key::Down) if bare && !hints.multiline => Do(Intent::FocusNext),
        _ => Pass,
    }
}

/// Movement keys of lists and sheets.
fn movement(key: &KeyEvent) -> Option<KeyAction> {
    Some(Do(match (key.key, typed(key)) {
        (Key::Up, _) | (_, Some('k')) => Intent::Up,
        (Key::Down, _) | (_, Some('j')) => Intent::Down,
        (Key::Home, _) | (_, Some('g')) => Intent::Top,
        (Key::End, _) | (_, Some('G')) => Intent::Bottom,
        (Key::Enter, _) => Intent::Activate,
        _ => return None,
    }))
}

/// The meaning of a key press in a context.
pub fn map_key(key: &KeyEvent, context: Context, hints: Hints) -> KeyAction {
    if let Some(action) = global(key, context, hints) {
        return action;
    }
    if context.takes_text() {
        return text(key, context, hints);
    }
    // Text of a message selected with the mouse: copying it comes first.
    if hints.selection && (key.is_ctrl('c') || key.is_ctrl('a')) {
        return Pass;
    }
    let code = key.key;
    let letter = typed(key);
    match context {
        Context::Help => match code {
            Key::Up => View(ViewCommand::ScrollHelp(-0.15)),
            Key::Down => View(ViewCommand::ScrollHelp(0.15)),
            _ => Do(Intent::Back),
        },
        // Stopped in the official app: everything but these keys waits.
        Context::Stopped => match (code, letter) {
            (Key::Enter, _) => Do(Intent::StartChat),
            (_, Some('q')) => Do(Intent::Back),
            _ => Nothing,
        },
        Context::UpgradeQuestion => match (code, letter) {
            (Key::Enter, _) | (_, Some('y' | 'Y')) => Do(Intent::Activate),
            (_, Some('n' | 'N' | 'q')) => Do(Intent::Back),
            _ => Nothing,
        },
        Context::Failed => match (code, letter) {
            (Key::Enter, _) | (_, Some('r')) => Do(Intent::Activate),
            (_, Some('q')) => Do(Intent::Back),
            _ => Nothing,
        },
        Context::Confirm => match (code, letter) {
            (Key::Enter, _) => Do(Intent::Activate),
            (_, Some('y' | 'Y')) => Do(Intent::Answer(true)),
            (_, Some('n' | 'N' | 'q')) => Do(Intent::Answer(false)),
            (Key::Left | Key::Right, _) => Do(Intent::FocusNext),
            _ => Nothing,
        },
        // The menu widget walks its own entries; picking one is the intent.
        Context::Menu => match (code, letter) {
            (_, Some(digit @ '1'..='9')) => Do(Intent::Pick(digit as usize - '1' as usize)),
            (_, Some('q')) => Do(Intent::Back),
            (_, Some('?')) => Do(Intent::ShowHelp),
            (Key::Up | Key::Down | Key::Home | Key::End | Key::Enter | Key::Char(' '), _) => Pass,
            _ => Nothing,
        },
        Context::Sheet => match (code, letter) {
            (Key::Left, _) | (_, Some('q')) => Do(Intent::Back),
            (Key::Right, _) | (_, Some(' ')) => Do(Intent::Activate),
            (_, Some('?')) => Do(Intent::ShowHelp),
            _ => movement(key).unwrap_or(Nothing),
        },
        Context::ChatList => match (code, letter) {
            (_, Some('/')) => Do(Intent::StartListSearch),
            (_, Some('u')) => Do(Intent::ToggleUnreadFilter),
            (_, Some('f')) => Do(Intent::ToggleFavoritesFilter),
            (_, Some('t')) => Do(Intent::CycleFilter),
            (_, Some('T')) => Do(Intent::ShowTagList),
            (_, Some('q')) => Do(Intent::ConfirmQuit),
            (_, Some('n')) => Do(Intent::ShowNewChat),
            (_, Some('p')) => Do(Intent::ShowProfiles),
            (_, Some('m')) => Do(Intent::ShowChatMenu(None)),
            (_, Some('i')) => KeyAction::SelectedChatInfo,
            (_, Some('s')) => Do(Intent::ShowSettings),
            (_, Some('?')) => Do(Intent::ShowHelp),
            (Key::Right, _) | (_, Some('l')) => Do(Intent::Focus(Focus::Conversation)),
            _ => movement(key).unwrap_or(Nothing),
        },
        Context::Conversation => match (code, letter) {
            _ if key.is_ctrl('c') => message(MessageAction::Copy),
            (_, Some('r')) => message(MessageAction::Reply),
            (_, Some('R')) => message(MessageAction::WhoReacted),
            (_, Some('e')) => message(MessageAction::Edit),
            (_, Some('c' | 'y')) => message(MessageAction::Copy),
            (_, Some('f')) => message(MessageAction::Forward),
            (_, Some('+' | 'a')) => message(MessageAction::React),
            (_, Some('v')) => message(MessageAction::Reveal),
            (Key::Delete, _) | (_, Some('d')) => Do(Intent::ShowDeleteMenu),
            (_, Some('i')) => message(MessageAction::Info),
            (_, Some('I')) => Do(Intent::ShowChatInfo(None)),
            (_, Some(' ')) => Do(Intent::ToggleMark),
            (_, Some('o')) => KeyAction::FileKey,
            (_, Some('s')) => message(MessageAction::SaveFile),
            (_, Some('x')) => message(MessageAction::CancelFile),
            (_, Some('Q')) => message(MessageAction::ShowQuoted),
            (_, Some('L')) => message(MessageAction::OpenLink),
            (_, Some('m')) => Do(Intent::ShowMessageMenu),
            (_, Some('/')) => Do(Intent::StartChatSearch),
            (_, Some('n')) => Do(Intent::SearchNext),
            (_, Some('N')) => Do(Intent::SearchPrev),
            (_, Some('?')) => Do(Intent::ShowHelp),
            (Key::Left, _) | (_, Some('h')) => Do(Intent::Focus(Focus::ChatList)),
            (_, Some('q')) => Do(Intent::Back),
            _ => movement(key).unwrap_or(Nothing),
        },
        _ => Nothing,
    }
}

/// A key press as the presentation layer's key mode takes it.
pub fn neutral(key: &KeyEvent) -> caute_presentation::keymode::KeyPress {
    use caute_presentation::keymode::{Key as Neutral, KeyPress};
    let command = key.mods.is_command();
    let neutral = match (key.key, typed(key)) {
        (Key::Enter, _) => Neutral::Enter,
        (Key::Escape, _) => Neutral::Escape,
        (_, Some(ch)) => Neutral::Char(ch),
        _ => Neutral::Other,
    };
    // Shift+Enter is a line break, never vim's Enter.
    let command = command || (key.key == Key::Enter && key.mods.shift);
    KeyPress { key: neutral, command }
}

/// The sections of the help layer: [`HELP`], then the vim keys from the
/// presentation layer's binding table and the slash commands from its
/// registry, so the help says what the keys and commands really do.
pub fn help_sections() -> Vec<(String, Vec<(String, String)>)> {
    let mut sections: Vec<(String, Vec<(String, String)>)> = HELP
        .iter()
        .map(|(section, keys)| ((*section).to_owned(), keys.iter().map(|(k, m)| ((*k).to_owned(), (*m).to_owned())).collect()))
        .collect();
    let mut vim = vec![("i  Esc".to_owned(), "INSERT to write / back to NORMAL".to_owned())];
    vim.extend(caute_presentation::keymode::NORMAL_KEYS.iter().filter(|binding| binding.keys != "i").map(|binding| (binding.keys.to_owned(), binding.words.to_owned())));
    vim.push(("other letters".to_owned(), "as in standard keys (e d f + Space...)".to_owned()));
    sections.push(("Vim keys (Settings → Keys, or /keys vim)".to_owned(), vim));
    let commands = caute_presentation::commands::COMMANDS.iter().map(|spec| (spec.usage(), spec.help.to_owned()));
    let mut commands: Vec<(String, String)> = commands.collect();
    commands.push(("//text".to_owned(), "send a message that starts with /".to_owned()));
    sections.push(("Commands (type / in the message field; Tab completes)".to_owned(), commands));
    sections
}

/// The key list of the help layer, by section.
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Everywhere",
        &[
            ("F1", "this list"),
            ("Esc", "close, cancel, go back"),
            ("Tab  Shift+Tab", "next / previous pane or field"),
            ("Ctrl+N", "new chat: invite, connect, address, group"),
            ("Ctrl+K", "search the chat list"),
            ("Alt+↑  Alt+↓  Alt+1-9", "previous / next chat, chat by number"),
            ("Ctrl+F  F3  Shift+F3", "search in the open chat, next / previous match"),
            ("Ctrl+G", "contact or group info"),
            ("Ctrl+P  Ctrl+,", "profiles / settings"),
            ("F10", "main menu"),
            ("F8", "light / dark"),
            ("PgUp  PgDn", "scroll the conversation"),
            ("Ctrl+Home  Ctrl+End", "oldest loaded message / newest"),
            ("Ctrl+Q", "quit"),
        ],
    ),
    (
        "Mouse",
        &[
            ("Click", "open a chat, follow a link, press a button"),
            ("Rest on a reaction", "who added it"),
            ("Right click", "menu of the chat, message, misspelled word or message field"),
            ("Drag  double click", "select text of a message; Ctrl+C copies it"),
            ("Wheel", "scroll; older messages load near the top"),
            ("Drop a file", "attach it to the message being written"),
        ],
    ),
    (
        "Chat list (when it has the focus)",
        &[
            ("↑ ↓  Home End  Enter", "move, open the chat"),
            ("/", "search by name"),
            ("u  f  t", "filter: unread / favourites / next kind or tag"),
            ("T", "tags (chat lists)"),
            ("m  i", "chat menu / contact or group info"),
            ("n  p  s", "new chat / profiles / settings"),
            ("q", "quit (asks first)"),
        ],
    ),
    (
        "Messages (↑ from the text field selects the newest)",
        &[
            ("↑ ↓  Home End", "select a message; older messages load as you go"),
            ("Enter  m", "menu of the message (or of the marked ones)"),
            ("r  e  c", "reply / edit / copy text"),
            ("f  +  R", "forward / react / who reacted"),
            ("d  Del", "delete: for me, for everyone, moderate"),
            ("Space", "mark for multi-select, then f, c or d"),
            ("o  s  x", "file: receive or open / save as / cancel transfer"),
            ("Q  L", "go to the quoted message / open the link"),
            ("v", "show or hide hidden text"),
            ("/  n  N", "search in this chat / next / previous match"),
            ("i  I", "message info / chat info"),
            ("q", "back to the chat list"),
        ],
    ),
    (
        "Writing",
        &[
            ("Enter", "send (save an edit, forward)"),
            ("Shift+Enter", "new line"),
            ("@name  Tab", "mention a group member"),
            ("Ctrl+O  Ctrl+U  Ctrl+Shift+X", "attach a file / remove the attachment"),
            ("Ctrl+R", "reply to the selected message"),
            ("Ctrl+T", "disappearing-message timer"),
            ("F7  Shift+F7", "suggestions for the next / previous misspelled word"),
            ("F9", "run one of your scripts on the selected text, or on all of it; Esc stops it"),
            ("Ctrl+C  Ctrl+X  Ctrl+V  Ctrl+A  Ctrl+Z", "copy, cut, paste, select all, undo"),
        ],
    ),
    (
        "Menus and dialogs",
        &[
            ("↑ ↓  Enter", "choose"),
            ("1-9", "pick a menu item by number"),
            ("y  n", "answer a question"),
            ("Tab  ↑ ↓", "move between the fields of a form"),
            ("type", "narrow a picker (forward, add member)"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use caute_ui::Mods;

    fn press(key: Key, mods: Mods, context: Context) -> KeyAction {
        let hints = Hints { conversation: true, ..Hints::default() };
        map_key(&KeyEvent::new(key, mods), context, hints)
    }

    #[test]
    fn enter_sends_and_shift_enter_is_the_fields() {
        assert_eq!(press(Key::Enter, Mods::NONE, Context::Composer), Do(Intent::Activate));
        assert_eq!(press(Key::Enter, Mods::SHIFT, Context::Composer), Pass);
        assert_eq!(press(Key::Char('a'), Mods::NONE, Context::Composer), Pass);
        assert_eq!(press(Key::Char('v'), Mods::CTRL, Context::Composer), Pass);
        assert_eq!(press(Key::Char('c'), Mods::CTRL, Context::Form), Pass);
    }

    #[test]
    fn page_keys_go_to_the_conversation_from_any_pane() {
        for context in [Context::Composer, Context::ChatList, Context::Conversation] {
            assert_eq!(press(Key::PageUp, Mods::NONE, context), View(ViewCommand::ScrollMessages(-0.9)));
        }
        assert_eq!(press(Key::PageDown, Mods::NONE, Context::Sheet), Do(Intent::PageDown));
        let none = map_key(&KeyEvent::new(Key::PageUp, Mods::NONE), Context::ChatList, Hints::default());
        assert_eq!(none, Do(Intent::PageUp));
    }

    #[test]
    fn letters_are_commands_only_where_nothing_is_typed() {
        assert_eq!(press(Key::Char('r'), Mods::NONE, Context::Conversation), message(MessageAction::Reply));
        assert_eq!(press(Key::Char('i'), Mods::SHIFT, Context::Conversation), Do(Intent::ShowChatInfo(None)));
        // R5
        assert_eq!(press(Key::Char('r'), Mods::SHIFT, Context::Conversation), message(MessageAction::WhoReacted));
        assert_eq!(press(Key::Char('n'), Mods::NONE, Context::ChatList), Do(Intent::ShowNewChat));
        assert_eq!(press(Key::Char('n'), Mods::CTRL, Context::Composer), Do(Intent::ShowNewChat));
        assert_eq!(press(Key::Char('f'), Mods::CTRL, Context::Composer), Do(Intent::StartChatSearch));
        assert_eq!(press(Key::Char('3'), Mods::NONE, Context::Menu), Do(Intent::Pick(2)));
        assert_eq!(press(Key::Down, Mods::NONE, Context::Menu), Pass);
        assert_eq!(press(Key::Escape, Mods::NONE, Context::Menu), Do(Intent::Back));
    }

    #[test]
    fn the_mention_popup_and_the_first_line_take_the_arrows() {
        let up = KeyEvent::new(Key::Up, Mods::NONE);
        assert_eq!(map_key(&up, Context::Composer, Hints::default()), Pass);
        let mention = Hints { mention: true, ..Hints::default() };
        assert_eq!(map_key(&up, Context::Composer, mention), Do(Intent::Edit(TextEdit::Up)));
        let first = Hints { first_line: true, ..Hints::default() };
        assert_eq!(map_key(&up, Context::Composer, first), Do(Intent::Edit(TextEdit::Up)));
        let selection = Hints { selection: true, ..Hints::default() };
        assert_eq!(map_key(&KeyEvent::new(Key::Char('c'), Mods::CTRL), Context::Conversation, selection), Pass);
    }
}
