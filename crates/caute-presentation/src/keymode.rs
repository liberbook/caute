//! The vim key mode as a state machine (the State pattern), with its key
//! bindings as data.
//!
//! The mode itself follows the focus: INSERT while a text field of the main
//! screen has it, NORMAL otherwise, so the presenter's focus stays the one
//! truth about where keys go. What the machine adds is the pending part of
//! a key sequence ([`Pending`]: `g` waiting for `g`, `t` or `T`; a chat
//! number waiting for Enter) and the meaning of each key. [`step`] is a
//! pure function from (pending, key, place) to (pending, outcome).
//!
//! [`NORMAL_KEYS`] is the single table of the single-key bindings: the
//! machine dispatches through it, and the status-line hints, the help list
//! and the action letters on files ([`file_letter`]) are read from it.
//!
//! Keys arrive described neutrally ([`KeyPress`]), so any front end can
//! feed them. Must not know about widgets, terminals or pixels.

use crate::appearance::KeyMode;
use crate::intent::{Focus, Intent, MessageAction, ScriptIntent, SpellingIntent};

/// A key as the machine needs to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A typed character, with its case.
    Char(char),
    Enter,
    Escape,
    /// Anything else (arrows, function keys): never the machine's.
    Other,
}

/// A key press: the key and whether a command modifier was held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Key,
    /// Ctrl, Alt or the logo key: the press is a shortcut, not vim's.
    pub command: bool,
}

impl KeyPress {
    pub fn char(ch: char) -> Self {
        Self { key: Key::Char(ch), command: false }
    }

    pub fn key(key: Key) -> Self {
        Self { key, command: false }
    }
}

/// Where the keys go, as the machine sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// NORMAL in the chat list.
    List,
    /// NORMAL in the conversation.
    Thread,
    /// INSERT: the composer has the keys.
    Insert,
    /// A layer, a search field, another screen: not the machine's.
    Elsewhere,
}

/// A key sequence begun and not finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pending {
    #[default]
    None,
    /// `g` was pressed: `gg`, `gt`, `gT`, or `g` alone (get the file).
    G,
    /// The first key of a two-key binding: `z` of `z=`, `]` of `]s`.
    Prefix(char),
    /// Digits of a chat number, waiting for Enter.
    Number(u32),
}

impl Pending {
    /// What the status line shows of it: `g`, `12`.
    pub fn shown(self) -> String {
        match self {
            Self::None => String::new(),
            Self::G => "g".to_owned(),
            Self::Prefix(first) => first.to_string(),
            Self::Number(number) => number.to_string(),
        }
    }
}

/// What a key press comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Do these, in order.
    Do(Vec<Intent>),
    /// Used, nothing to do (a sequence goes on, or was cancelled).
    Wait,
    /// Not the machine's: the front end's standard key map decides.
    Pass,
}

/// What a single key does in NORMAL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Intents(&'static [Intent]),
    /// A message action on the current message (only in the conversation).
    Message(MessageAction),
    /// Start a key sequence.
    Begin(Pending),
    /// Search in the pane that has the keys.
    Search,
    /// Write a slash command: the composer, with `/` typed.
    Commands,
}

/// A row of the binding table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// The keys as written in hints and help (`j`, `gt`, `1…9 ↵`).
    pub keys: &'static str,
    /// What they do, in a few words.
    pub words: &'static str,
    /// The key that starts it, when it is a single typed character.
    pub key: Option<char>,
    pub act: Act,
    /// It means something in the conversation only.
    pub thread_only: bool,
}

const fn bind(key: char, keys: &'static str, words: &'static str, act: Act, thread_only: bool) -> Binding {
    Binding { keys, words, key: Some(key), act, thread_only }
}

const fn sequence(keys: &'static str, words: &'static str) -> Binding {
    Binding { keys, words, key: None, act: Act::Intents(&[]), thread_only: false }
}

/// Two keys, one after the other, that do something in the conversation.
const fn chord(keys: &'static str, words: &'static str, act: &'static [Intent]) -> Binding {
    Binding { keys, words, key: None, act: Act::Intents(act), thread_only: true }
}

impl Binding {
    /// The two keys of a [`chord`]. (`gg` and its like are done by the
    /// machine itself: `g` alone means something, too.)
    fn chord(&self) -> Option<(char, char)> {
        let mut keys = self.keys.chars();
        match (self.key, &self.act) {
            (None, Act::Intents(act)) if !act.is_empty() => Some((keys.next()?, keys.next()?)),
            _ => None,
        }
    }
}

/// The keys of NORMAL, as the soft design's table "Keys in each mode" gives them.
pub const NORMAL_KEYS: &[Binding] = &[
    bind('j', "j", "move down", Act::Intents(&[Intent::Down]), false),
    bind('k', "k", "move up", Act::Intents(&[Intent::Up]), false),
    bind('G', "G", "newest", Act::Intents(&[Intent::Bottom]), false),
    bind('g', "g", "get file", Act::Begin(Pending::G), false),
    sequence("gg", "oldest"),
    sequence("gt", "next chat"),
    sequence("gT", "previous chat"),
    bind('r', "r", "reply", Act::Message(MessageAction::Reply), true),
    bind('R', "R", "who reacted", Act::Message(MessageAction::WhoReacted), true),
    bind('o', "o", "open file", Act::Message(MessageAction::OpenFile), true),
    bind('s', "s", "save file", Act::Message(MessageAction::SaveFile), true),
    bind('x', "x", "stop transfer", Act::Message(MessageAction::CancelFile), true),
    bind('/', "/", "search", Act::Search, false),
    bind('i', "i", "write", Act::Intents(&[Intent::Focus(Focus::Composer)]), false),
    bind('n', "n", "new chat", Act::Intents(&[Intent::ShowNewChat]), false),
    bind('a', "a", "attach file", Act::Intents(&[Intent::ShowAttach]), true),
    bind(':', ":", "command", Act::Commands, false),
    // As vim filters text through a program. It works on the message being
    // written, and the keys stay in NORMAL.
    bind('!', "!", "run a script", Act::Intents(&[Intent::Scripts(ScriptIntent::ShowList)]), true),
    sequence("1…9 ↵", "chat by number"),
    // The spelling of the message being written, with vim's own keys. The
    // keys stay in NORMAL; only the composer's caret moves.
    chord("]s", "next misspelled word", &[Intent::Spelling(SpellingIntent::Step { forward: true })]),
    chord("[s", "previous misspelled word", &[Intent::Spelling(SpellingIntent::Step { forward: false })]),
    chord("z=", "suggestions", &[Intent::Spelling(SpellingIntent::Suggest)]),
    chord("zg", "add to dictionary", &[Intent::Spelling(SpellingIntent::AddHere)]),
];

/// The letter that acts on a file in the vim table (`o`pen, `s`ave,
/// `g`et), for views that mark it on the action: from [`NORMAL_KEYS`].
pub fn file_letter(action: MessageAction) -> Option<char> {
    if action == MessageAction::ReceiveFile {
        return NORMAL_KEYS.iter().find(|binding| binding.act == Act::Begin(Pending::G)).and_then(|binding| binding.key);
    }
    NORMAL_KEYS.iter().find(|binding| binding.act == Act::Message(action)).and_then(|binding| binding.key)
}

/// The short word on a file line's action, with its vim letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortLabel {
    /// "Open", "Save", "Get" or "Stop".
    pub word: &'static str,
    /// The NORMAL key that does it (from [`NORMAL_KEYS`], via [`file_letter`]).
    pub letter: Option<char>,
    /// Where the letter is in `word` (a char index, case ignored), for
    /// underlining; `None` when the word does not contain it ("Stop", x).
    pub at: Option<usize>,
}

/// The short label of a file action ([`MessageAction::OpenFile`],
/// `SaveFile`, `ReceiveFile`, `CancelFile`); `None` for other actions.
pub fn short_label(action: MessageAction) -> Option<ShortLabel> {
    let word = match action {
        MessageAction::OpenFile => "Open",
        MessageAction::SaveFile => "Save",
        MessageAction::ReceiveFile => "Get",
        MessageAction::CancelFile => "Stop",
        _ => return None,
    };
    let letter = file_letter(action);
    let at = letter.and_then(|letter| word.chars().position(|ch| ch.eq_ignore_ascii_case(&letter)));
    Some(ShortLabel { word, letter, at })
}

/// One step of the machine.
pub fn step(pending: Pending, press: KeyPress, place: Place) -> (Pending, Outcome) {
    if place == Place::Elsewhere {
        return (Pending::None, Outcome::Pass);
    }
    if place == Place::Insert {
        let outcome = match press.key {
            Key::Escape if !press.command => Outcome::Do(vec![Intent::Focus(Focus::Conversation)]),
            _ => Outcome::Pass,
        };
        return (Pending::None, outcome);
    }
    if press.command {
        return (Pending::None, Outcome::Pass);
    }
    match (pending, press.key) {
        (Pending::G, Key::Char('g')) => (Pending::None, Outcome::Do(vec![Intent::Top])),
        (Pending::G, Key::Char('t')) => (Pending::None, Outcome::Do(vec![Intent::GoToChat(crate::intent::ChatJump::Next)])),
        (Pending::G, Key::Char('T')) => (Pending::None, Outcome::Do(vec![Intent::GoToChat(crate::intent::ChatJump::Previous)])),
        (Pending::G | Pending::Number(_) | Pending::Prefix(_), Key::Escape) => (Pending::None, Outcome::Wait),
        (Pending::G, _) => {
            // `g` alone gets the file; the key after it counts as well.
            let mut intents = if place == Place::Thread { vec![Intent::Message(MessageAction::ReceiveFile)] } else { Vec::new() };
            match step(Pending::None, press, place) {
                (next, Outcome::Do(more)) => {
                    intents.extend(more);
                    (next, Outcome::Do(intents))
                }
                (next, _) => (next, Outcome::Do(intents)),
            }
        }
        (Pending::Prefix(first), Key::Char(second)) => {
            let binding = NORMAL_KEYS.iter().find(|binding| binding.chord() == Some((first, second)));
            match binding.map(|binding| &binding.act) {
                Some(Act::Intents(intents)) => (Pending::None, Outcome::Do(intents.to_vec())),
                // As in vim, an unknown pair does nothing at all.
                _ => (Pending::None, Outcome::Wait),
            }
        }
        (Pending::Prefix(_), _) => (Pending::None, Outcome::Pass),
        (Pending::Number(number), Key::Char(digit @ '0'..='9')) => {
            let number = (number * 10 + digit.to_digit(10).unwrap_or(0)).min(9999);
            (Pending::Number(number), Outcome::Wait)
        }
        (Pending::Number(number), Key::Enter) => (Pending::None, Outcome::Do(vec![Intent::GoToChat(crate::intent::ChatJump::Number(number as usize))])),
        (Pending::Number(_), _) => step(Pending::None, press, place),
        (Pending::None, Key::Char(digit @ '1'..='9')) => (Pending::Number(digit.to_digit(10).unwrap_or(1)), Outcome::Wait),
        (Pending::None, Key::Char(ch)) => match NORMAL_KEYS.iter().find(|binding| binding.key == Some(ch)) {
            Some(binding) if binding.thread_only && place != Place::Thread => (Pending::None, Outcome::Pass),
            Some(binding) => match &binding.act {
                Act::Commands => (Pending::None, Outcome::Do(vec![Intent::WriteCommand])),
                Act::Intents(intents) => (Pending::None, Outcome::Do(intents.to_vec())),
                Act::Message(action) => (Pending::None, Outcome::Do(vec![Intent::Message(*action)])),
                Act::Begin(next) => (*next, Outcome::Wait),
                Act::Search => {
                    let search = if place == Place::Thread { Intent::StartChatSearch } else { Intent::StartListSearch };
                    (Pending::None, Outcome::Do(vec![search]))
                }
            },
            None if place == Place::Thread && NORMAL_KEYS.iter().filter_map(Binding::chord).any(|(first, _)| first == ch) => {
                (Pending::Prefix(ch), Outcome::Wait)
            }
            None => (Pending::None, Outcome::Pass),
        },
        (Pending::None, _) => (Pending::None, Outcome::Pass),
    }
}

/// A key hint of a status line: keys and what they do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyHint {
    /// Each key cap: `["Ctrl K"]`, `["j", "k"]`.
    pub keys: Vec<&'static str>,
    pub words: &'static str,
}

fn hint(keys: &[&'static str], words: &'static str) -> KeyHint {
    KeyHint { keys: keys.to_vec(), words }
}

fn binding_hint(keys: &str) -> Option<KeyHint> {
    NORMAL_KEYS.iter().find(|binding| binding.keys == keys).map(|binding| hint(&[binding.keys], binding.words))
}

/// The hints of the status line for the place the keys go, in vim mode.
/// The words come from [`NORMAL_KEYS`]; `j k` share one hint.
pub fn vim_hints(place: Place) -> Vec<KeyHint> {
    match place {
        Place::Thread => {
            let mut hints = vec![hint(&["j", "k"], "move")];
            hints.extend(["r", "g", "gt"].into_iter().filter_map(binding_hint));
            hints
        }
        Place::List => {
            let mut hints = vec![hint(&["j", "k"], "move"), hint(&["↵"], "open")];
            hints.extend(["1…9 ↵", "i", ":"].into_iter().filter_map(binding_hint));
            hints
        }
        Place::Insert => vec![hint(&["Esc"], "normal"), hint(&["/"], "command"), hint(&["↵"], "send")],
        Place::Elsewhere => vec![hint(&["Esc"], "back")],
    }
}

/// The hints of the status line in standard mode: the visible shortcuts
/// the soft design names.
pub fn standard_hints(place: Place) -> Vec<KeyHint> {
    let mut hints = vec![hint(&["Ctrl K"], "search"), hint(&["Alt ↑↓"], "switch chat")];
    if place == Place::Insert {
        hints.push(hint(&["/"], "command"));
        hints.push(hint(&["Ctrl U"], "attach"));
    } else {
        hints.push(hint(&["Alt 1…9"], "chat"));
    }
    hints
}

/// The words of the actions a grid view writes as buttons, in the manner
/// of the key mode: standard keys bracket the whole word (`[+ new]`,
/// `[open]`), vim keys bracket the key that does it (`[n]ew`, `[o]pen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActionWords {
    pub keys: KeyMode,
}

impl ActionWords {
    pub fn new(keys: KeyMode) -> Self {
        Self { keys }
    }

    fn vim(self) -> bool {
        self.keys == KeyMode::Vim
    }

    /// `word` with the key of its NORMAL binding marked: `[n]ew`; the
    /// whole word in brackets when it does not start with the key.
    fn keyed(letter: char, word: &str) -> String {
        match word.strip_prefix(letter) {
            Some(rest) => format!("[{letter}]{rest}"),
            None => format!("[{letter}]{word}"),
        }
    }

    /// Start a chat (above the chat list).
    pub fn new_chat(self) -> String {
        if self.vim() { Self::keyed('n', "new") } else { "[+ new]".to_owned() }
    }

    /// Attach a file (the end of the prompt line).
    pub fn attach(self) -> String {
        if self.vim() { Self::keyed('a', "attach") } else { "[+ attach]".to_owned() }
    }

    /// Send what was written (Enter sends in both modes).
    pub fn send(self) -> String {
        self.submit("Send")
    }

    /// The composer's button for its action (`Send`, `Save` while
    /// editing, `Forward`), which Enter does: `[save ↵]` or `[↵] save`.
    pub fn submit(self, action: &str) -> String {
        let word = action.to_lowercase();
        if self.vim() { format!("[↵] {word}") } else { format!("[{word} ↵]") }
    }

    /// A file action as a button: `[open]` or `[o]pen`; an action
    /// without a key is its first word in brackets in both modes.
    pub fn file(self, action: MessageAction) -> String {
        let label = short_label(action);
        let word = label.map_or_else(
            || action.label().split(' ').next().unwrap_or_default().to_lowercase(),
            |label| label.word.to_lowercase(),
        );
        match (self.vim(), label.and_then(|label| label.letter)) {
            (true, Some(letter)) => Self::keyed(letter, &word),
            _ => format!("[{word}]"),
        }
    }

    /// Send a failed message again.
    pub fn retry(self) -> String {
        "[retry]".to_owned()
    }
}

/// A hint as a terminal writes it: `ctrl+k find`, `j k move`.
pub fn terminal_words(hint: &KeyHint) -> String {
    let keys: Vec<String> = hint
        .keys
        .iter()
        .map(|keys| {
            let keys = keys.to_lowercase().replace('…', "-");
            ["ctrl ", "alt ", "shift "].iter().fold(keys, |keys, modifier| keys.replace(modifier, &modifier.replace(' ', "+")))
        })
        .collect();
    format!("{} {}", keys.join(" "), hint.words)
}

/// The two or three hints of a grid view's status line, worded: what
/// matters most here in this key mode. A view may leave them out when
/// the line is short of room.
pub fn terminal_hints(keys: KeyMode, place: Place) -> Vec<String> {
    let hints = match (keys, place) {
        (KeyMode::Standard, Place::List) => vec![hint(&["Alt 1…9"], "chat"), hint(&["Ctrl K"], "find"), hint(&["Ctrl N"], "new")],
        (KeyMode::Standard, Place::Insert) => {
            vec![hint(&["Alt 1…9"], "chat"), hint(&["Ctrl K"], "find"), hint(&["↑"], "select message")]
        }
        (KeyMode::Standard, Place::Thread) => vec![hint(&["Alt 1…9"], "chat"), hint(&["↵"], "actions"), hint(&["Esc"], "prompt")],
        (KeyMode::Vim, Place::Thread) => vec![hint(&["gt"], "next chat"), hint(&["1…9 ↵"], "go to chat")],
        (KeyMode::Vim, Place::List) => vec![hint(&["j", "k"], "move"), hint(&["↵"], "open"), hint(&["1…9 ↵"], "go to chat")],
        (KeyMode::Vim, Place::Insert) => vec![hint(&["Esc"], "normal"), hint(&["↵"], "send")],
        (_, Place::Elsewhere) => vec![hint(&["Esc"], "back")],
    };
    hints.iter().map(terminal_words).collect()
}

/// What the prompt line says in NORMAL, where nothing is being written:
/// `i write · / search · : command · j k move · r reply`.
pub fn normal_prompt_words() -> String {
    let mut hints: Vec<KeyHint> = ["i", "/", ":"].into_iter().filter_map(binding_hint).collect();
    hints.push(hint(&["j", "k"], "move"));
    hints.extend(binding_hint("r"));
    hints.iter().map(terminal_words).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(keys: &[KeyPress], place: Place) -> (Pending, Vec<Outcome>) {
        let mut pending = Pending::None;
        let mut outcomes = Vec::new();
        for key in keys {
            let (next, outcome) = step(pending, *key, place);
            pending = next;
            outcomes.push(outcome);
        }
        (pending, outcomes)
    }

    fn chars(text: &str) -> Vec<KeyPress> {
        text.chars().map(KeyPress::char).collect()
    }

    fn last(keys: &[KeyPress], place: Place) -> Outcome {
        run(keys, place).1.pop().unwrap()
    }

    fn does(intents: &[Intent]) -> Outcome {
        Outcome::Do(intents.to_vec())
    }

    /// Every row of the design's table "Keys in each mode", vim column.
    #[test]
    fn every_row_of_the_design_table() {
        // Write a message: i.
        assert_eq!(last(&chars("i"), Place::Thread), does(&[Intent::Focus(Focus::Composer)]));
        assert_eq!(last(&chars("i"), Place::List), does(&[Intent::Focus(Focus::Composer)]));
        // Send: Enter in INSERT is the field's (the standard map sends).
        assert_eq!(last(&[KeyPress::key(Key::Enter)], Place::Insert), Outcome::Pass);
        // New line: Shift Enter, the field's too.
        // Leave the field: Esc → NORMAL.
        assert_eq!(last(&[KeyPress::key(Key::Escape)], Place::Insert), does(&[Intent::Focus(Focus::Conversation)]));
        // Typing in INSERT is the field's.
        assert_eq!(last(&chars("j"), Place::Insert), Outcome::Pass);
        // Move between messages: j / k.
        assert_eq!(last(&chars("j"), Place::Thread), does(&[Intent::Down]));
        assert_eq!(last(&chars("k"), Place::Thread), does(&[Intent::Up]));
        // Newest / oldest: G / gg.
        assert_eq!(last(&chars("G"), Place::Thread), does(&[Intent::Bottom]));
        assert_eq!(run(&chars("gg"), Place::Thread), (Pending::None, vec![Outcome::Wait, does(&[Intent::Top])]));
        // Reply: r.
        assert_eq!(last(&chars("r"), Place::Thread), does(&[Intent::Message(MessageAction::Reply)]));
        // Who reacted: R (R5).
        assert_eq!(last(&chars("R"), Place::Thread), does(&[Intent::Message(MessageAction::WhoReacted)]));
        assert_eq!(last(&chars("R"), Place::List), Outcome::Pass);
        // Open / save / get a file: o / s / g.
        assert_eq!(last(&chars("o"), Place::Thread), does(&[Intent::Message(MessageAction::OpenFile)]));
        assert_eq!(last(&chars("s"), Place::Thread), does(&[Intent::Message(MessageAction::SaveFile)]));
        let got = last(&[KeyPress::char('g'), KeyPress::char('j')], Place::Thread);
        assert_eq!(got, does(&[Intent::Message(MessageAction::ReceiveFile), Intent::Down]), "g then another key: get, then the key");
        // Search: /.
        assert_eq!(last(&chars("/"), Place::Thread), does(&[Intent::StartChatSearch]));
        assert_eq!(last(&chars("/"), Place::List), does(&[Intent::StartListSearch]));
        // Next / previous chat: gt / gT.
        assert_eq!(last(&chars("gt"), Place::Thread), does(&[Intent::GoToChat(crate::intent::ChatJump::Next)]));
        assert_eq!(last(&chars("gT"), Place::List), does(&[Intent::GoToChat(crate::intent::ChatJump::Previous)]));
        // Go to chat by number: 1…9 then Enter (more digits too).
        let mut keys = chars("12");
        keys.push(KeyPress::key(Key::Enter));
        assert_eq!(run(&keys, Place::List), (Pending::None, vec![Outcome::Wait, Outcome::Wait, does(&[Intent::GoToChat(crate::intent::ChatJump::Number(12))])]));
        // Commands: `:` opens the composer with a slash.
        assert_eq!(last(&chars(":"), Place::Thread), does(&[Intent::WriteCommand]));
    }

    #[test]
    fn sequences_cancel_and_other_keys_pass() {
        let (pending, outcomes) = run(&[KeyPress::char('g'), KeyPress::key(Key::Escape)], Place::Thread);
        assert_eq!((pending, outcomes[1].clone()), (Pending::None, Outcome::Wait));
        let (pending, _) = run(&chars("3"), Place::List);
        assert_eq!(pending, Pending::Number(3));
        assert_eq!(pending.shown(), "3");
        // A digit sequence ended by another key: that key counts.
        assert_eq!(last(&chars("3j"), Place::List), does(&[Intent::Down]));
        // Keys vim does not name go to the standard map (e, d, +, Space...).
        assert_eq!(last(&chars("e"), Place::Thread), Outcome::Pass);
        assert_eq!(last(&chars("r"), Place::List), Outcome::Pass, "reply needs a message");
        assert_eq!(step(Pending::G, KeyPress::char('x'), Place::Elsewhere), (Pending::None, Outcome::Pass));
        let ctrl = KeyPress { key: Key::Char('k'), command: true };
        assert_eq!(step(Pending::None, ctrl, Place::Thread).1, Outcome::Pass);
    }

    #[test]
    fn hints_and_letters_come_from_the_table() {
        assert_eq!(file_letter(MessageAction::OpenFile), Some('o'));
        assert_eq!(file_letter(MessageAction::SaveFile), Some('s'));
        assert_eq!(file_letter(MessageAction::ReceiveFile), Some('g'));
        assert_eq!(file_letter(MessageAction::CancelFile), Some('x'));
        let short = |action| short_label(action).map(|s| (s.word, s.letter, s.at));
        assert_eq!(short(MessageAction::OpenFile), Some(("Open", Some('o'), Some(0))));
        assert_eq!(short(MessageAction::SaveFile), Some(("Save", Some('s'), Some(0))));
        assert_eq!(short(MessageAction::ReceiveFile), Some(("Get", Some('g'), Some(0))));
        assert_eq!(short(MessageAction::CancelFile), Some(("Stop", Some('x'), None)));
        assert_eq!(short(MessageAction::Reply), None);
        assert_eq!(MessageAction::SaveFile.short_label(), short_label(MessageAction::SaveFile));
        let words: Vec<&str> = vim_hints(Place::Thread).iter().map(|hint| hint.words).collect();
        assert_eq!(words, ["move", "reply", "get file", "next chat"]);
        for place in [Place::List, Place::Thread, Place::Insert] {
            assert!(!standard_hints(place).is_empty());
        }
    }

    #[test]
    fn action_words_bracket_the_word_or_the_key() {
        let std = ActionWords::new(KeyMode::Standard);
        let vim = ActionWords::new(KeyMode::Vim);
        assert_eq!((std.new_chat(), vim.new_chat()), ("[+ new]".to_owned(), "[n]ew".to_owned()));
        assert_eq!((std.attach(), vim.attach()), ("[+ attach]".to_owned(), "[a]ttach".to_owned()));
        assert_eq!(std.send(), "[send ↵]");
        assert_eq!(std.submit("Save"), "[save ↵]");
        assert_eq!(vim.submit("Save"), "[↵] save");
        assert!(vim.send().contains("[↵]"));
        assert_eq!(std.file(MessageAction::OpenFile), "[open]");
        assert_eq!(std.file(MessageAction::SaveFile), "[save]");
        assert_eq!(std.file(MessageAction::ReceiveFile), "[get]");
        assert_eq!(std.file(MessageAction::CancelFile), "[stop]");
        assert_eq!(vim.file(MessageAction::OpenFile), "[o]pen");
        assert_eq!(vim.file(MessageAction::SaveFile), "[s]ave");
        assert_eq!(vim.file(MessageAction::ReceiveFile), "[g]et");
        assert_eq!(vim.file(MessageAction::CancelFile), "[x]stop");
        assert_eq!(std.retry(), "[retry]");
        assert_eq!(vim.retry(), "[retry]");
        // The letters are the bindings' keys.
        for (action, key) in [(MessageAction::OpenFile, 'o'), (MessageAction::SaveFile, 's'), (MessageAction::ReceiveFile, 'g')] {
            assert!(vim.file(action).starts_with(&format!("[{key}]")));
        }
    }

    #[test]
    fn n_and_a_start_a_chat_and_attach() {
        assert_eq!(step(Pending::None, KeyPress::char('n'), Place::List).1, Outcome::Do(vec![Intent::ShowNewChat]));
        assert_eq!(step(Pending::None, KeyPress::char('n'), Place::Thread).1, Outcome::Do(vec![Intent::ShowNewChat]));
        assert_eq!(step(Pending::None, KeyPress::char('a'), Place::Thread).1, Outcome::Do(vec![Intent::ShowAttach]));
        assert_eq!(step(Pending::None, KeyPress::char('a'), Place::List).1, Outcome::Pass, "no chat to attach to");
    }

    #[test]
    fn terminal_hints_are_two_or_three_short_words() {
        for keys in KeyMode::ALL {
            for place in [Place::List, Place::Thread, Place::Insert] {
                let hints = terminal_hints(keys, place);
                assert!((2..=3).contains(&hints.len()), "{keys:?} {place:?}: {hints:?}");
                for hint in &hints {
                    assert!(hint.chars().all(|c| c.is_ascii() || "↓✓↵…·↑".contains(c)), "{hint}");
                }
            }
        }
        assert_eq!(terminal_hints(KeyMode::Standard, Place::Insert), ["alt+1-9 chat", "ctrl+k find", "↑ select message"]);
        assert_eq!(terminal_hints(KeyMode::Vim, Place::Thread), ["gt next chat", "1-9 ↵ go to chat"]);
        assert_eq!(normal_prompt_words(), "i write · / search · : command · j k move · r reply");
    }
}
