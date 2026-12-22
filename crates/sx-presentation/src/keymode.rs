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

use crate::intent::{Focus, Intent, MessageAction};
use crate::text::TextEdit;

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
    /// Digits of a chat number, waiting for Enter.
    Number(u32),
}

impl Pending {
    /// What the status line shows of it: `g`, `12`.
    pub fn shown(self) -> String {
        match self {
            Self::None => String::new(),
            Self::G => "g".to_owned(),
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
    bind('o', "o", "open file", Act::Message(MessageAction::OpenFile), true),
    bind('s', "s", "save file", Act::Message(MessageAction::SaveFile), true),
    bind('x', "x", "stop transfer", Act::Message(MessageAction::CancelFile), true),
    bind('/', "/", "search", Act::Search, false),
    bind('i', "i", "write", Act::Intents(&[Intent::Focus(Focus::Composer)]), false),
    bind(':', ":", "commands", Act::Commands, false),
    sequence("1…9 ↵", "chat by number"),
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
        (Pending::G | Pending::Number(_), Key::Escape) => (Pending::None, Outcome::Wait),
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
                Act::Commands => {
                    (Pending::None, Outcome::Do(vec![Intent::Focus(Focus::Composer), Intent::Edit(TextEdit::Insert("/".to_owned()))]))
                }
                Act::Intents(intents) => (Pending::None, Outcome::Do(intents.to_vec())),
                Act::Message(action) => (Pending::None, Outcome::Do(vec![Intent::Message(*action)])),
                Act::Begin(next) => (*next, Outcome::Wait),
                Act::Search => {
                    let search = if place == Place::Thread { Intent::StartChatSearch } else { Intent::StartListSearch };
                    (Pending::None, Outcome::Do(vec![search]))
                }
            },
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
        assert_eq!(last(&chars(":"), Place::Thread), does(&[Intent::Focus(Focus::Composer), Intent::Edit(TextEdit::Insert("/".into()))]));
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
}
