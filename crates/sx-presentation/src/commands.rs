//! Slash commands of the composer (the Command pattern, as data).
//!
//! [`COMMANDS`] is the one registry: completion, the hint line above the
//! field, the help list and execution all read it, so adding a command is
//! one entry there and one arm in [`Command::intents`]. Parsing is pure:
//! text in, a [`Parsed`] value out. Every command stands for intents that
//! exist already; none is a rule of its own.
//!
//! Must not run anything: the presenter does that with the intents.

use sx_domain::{ChatRef, NotificationMode};

use crate::appearance::{KeyMode, UiStyle};
use crate::intent::{AppearanceIntent, Intent, MessageAction};
use crate::text::TextEdit;

/// What follows a command's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Argument {
    None,
    /// Free text that may be left out.
    Optional(&'static str),
    /// Free text that must be given.
    Required(&'static str),
    /// One of these words.
    Choice(&'static [&'static str]),
}

/// One entry of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub argument: Argument,
    pub help: &'static str,
}

impl CommandSpec {
    /// How to write it: `/style normal|minimal|bubbles`, `/find <text>`.
    pub fn usage(&self) -> String {
        match self.argument {
            Argument::None => format!("/{}", self.name),
            Argument::Optional(what) => format!("/{} [{what}]", self.name),
            Argument::Required(what) => format!("/{} <{what}>", self.name),
            Argument::Choice(words) => format!("/{} {}", self.name, words.join("|")),
        }
    }
}

const fn spec(name: &'static str, argument: Argument, help: &'static str) -> CommandSpec {
    CommandSpec { name, argument, help }
}

/// Every command, in the order the hint line offers them.
pub const COMMANDS: &[CommandSpec] = &[
    spec("file", Argument::Optional("path"), "attach a file (the file browser, or the file at the path)"),
    spec("find", Argument::Optional("text"), "search in this chat"),
    spec("mute", Argument::None, "no notifications from this chat"),
    spec("unmute", Argument::None, "notifications from this chat again"),
    spec("quote", Argument::None, "reply to the current message, or to the newest"),
    spec("info", Argument::None, "contact or group info"),
    spec("new", Argument::None, "new chat: invite, connect, address, group"),
    spec("connect", Argument::Required("link"), "connect through a SimpleX link"),
    spec("profile", Argument::None, "your profiles"),
    spec("settings", Argument::None, "settings"),
    spec("timer", Argument::None, "disappearing-message timer"),
    spec("read", Argument::None, "mark this chat read"),
    spec("style", Argument::Choice(&["normal", "minimal", "bubbles"]), "interface style"),
    spec("keys", Argument::Choice(&["standard", "vim"]), "key mode"),
    spec("theme", Argument::Choice(&["light", "dark"]), "colours"),
    spec("help", Argument::None, "keys and commands"),
    spec("quit", Argument::None, "quit"),
];

/// A command with its argument, ready to be turned into intents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    File(Option<String>),
    Find(Option<String>),
    Mute,
    Unmute,
    Quote,
    Info,
    New,
    Connect(String),
    Profile,
    Settings,
    Timer,
    Read,
    Style(UiStyle),
    Keys(KeyMode),
    Theme { dark: bool },
    Help,
    Quit,
}

/// What a line of the composer is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    /// Not a command: send it as it is.
    Text,
    /// `//text`: a message that starts with `/`; send this.
    Literal(String),
    Command(Command),
    /// `/name` that is no command.
    Unknown(String),
    /// A command written wrong: what to say.
    Invalid(String),
}

/// What the text of the composer is.
pub fn parse(text: &str) -> Parsed {
    let Some(rest) = text.strip_prefix('/') else {
        return Parsed::Text;
    };
    if rest.starts_with('/') {
        return Parsed::Literal(rest.to_owned());
    }
    let (name, argument) = match rest.split_once(char::is_whitespace) {
        Some((name, argument)) => (name, argument.trim()),
        None => (rest.trim_end(), ""),
    };
    let Some(spec) = COMMANDS.iter().find(|spec| spec.name == name) else {
        return Parsed::Unknown(name.to_owned());
    };
    let given = (!argument.is_empty()).then(|| argument.to_owned());
    match spec.argument {
        Argument::None if given.is_some() => return Parsed::Invalid(format!("/{name} takes nothing after it.")),
        Argument::Required(_) if given.is_none() => return Parsed::Invalid(format!("Write it as {}.", spec.usage())),
        Argument::Choice(words) if !words.contains(&argument) => {
            return Parsed::Invalid(format!("Write it as {}.", spec.usage()))
        }
        _ => {}
    }
    Parsed::Command(match name {
        "file" => Command::File(given),
        "find" => Command::Find(given),
        "mute" => Command::Mute,
        "unmute" => Command::Unmute,
        "quote" => Command::Quote,
        "info" => Command::Info,
        "new" => Command::New,
        "connect" => Command::Connect(argument.to_owned()),
        "profile" => Command::Profile,
        "settings" => Command::Settings,
        "timer" => Command::Timer,
        "read" => Command::Read,
        "style" => Command::Style(UiStyle::from_word(argument).unwrap_or_default()),
        "keys" => Command::Keys(KeyMode::from_word(argument).unwrap_or_default()),
        "theme" => Command::Theme { dark: argument == "dark" },
        "help" => Command::Help,
        _ => Command::Quit,
    })
}

/// What the presenter knows when it runs a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Situation {
    /// The open chat.
    pub chat: Option<ChatRef>,
    /// A message of the conversation is selected (else `/quote` takes the newest).
    pub selected: bool,
}

impl Command {
    /// The intents the command stands for, in order.
    pub fn intents(&self, at: Situation) -> Vec<Intent> {
        let chat = |make: &dyn Fn(ChatRef) -> Intent| at.chat.map(make).into_iter().collect::<Vec<_>>();
        match self {
            Self::File(None) => vec![Intent::ShowAttach],
            Self::File(Some(path)) => vec![Intent::ShowAttach, Intent::Paste(path.clone())],
            Self::Find(None) => vec![Intent::StartChatSearch],
            Self::Find(Some(text)) => vec![Intent::StartChatSearch, Intent::Edit(TextEdit::Insert(text.clone())), Intent::Activate],
            Self::Mute => chat(&|chat| Intent::SetNotifications(chat, NotificationMode::Muted)),
            Self::Unmute => chat(&|chat| Intent::SetNotifications(chat, NotificationMode::All)),
            Self::Quote if at.selected => vec![Intent::Message(MessageAction::Reply)],
            // Up from the field selects the newest message.
            Self::Quote => vec![Intent::Edit(TextEdit::Up), Intent::Message(MessageAction::Reply)],
            Self::Info => vec![Intent::ShowChatInfo(None)],
            Self::New => vec![Intent::ShowNewChat],
            Self::Connect(link) => vec![Intent::ConnectVia(link.clone())],
            Self::Profile => vec![Intent::ShowProfiles],
            Self::Settings => vec![Intent::ShowSettings],
            Self::Timer => vec![Intent::ShowTimerMenu],
            Self::Read => chat(&|chat| Intent::MarkChatRead(chat)),
            Self::Style(style) => vec![Intent::Appearance(AppearanceIntent::SetStyle(*style))],
            Self::Keys(mode) => vec![Intent::Appearance(AppearanceIntent::SetKeyMode(*mode))],
            Self::Theme { dark } => vec![Intent::Appearance(AppearanceIntent::SetTheme { dark: *dark })],
            Self::Help => vec![Intent::ShowHelp],
            Self::Quit => vec![Intent::Quit],
        }
    }

    /// Whether writing goes on after it (the composer keeps the focus).
    pub fn keeps_writing(&self) -> bool {
        matches!(self, Self::Mute | Self::Unmute | Self::Read | Self::Style(_) | Self::Keys(_) | Self::Theme { .. } | Self::Quote)
    }
}

/// The hint line above the field while a command is being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandHint {
    /// The commands that match what is typed, as `/name`.
    pub names: Vec<String>,
    /// The one Tab completes to, in `names`.
    pub selected: usize,
    /// How to write the command once its name is complete, and what it does.
    pub usage: Option<(String, String)>,
}

/// The commands whose names start with `prefix` (without the slash).
pub fn matching(prefix: &str) -> Vec<&'static CommandSpec> {
    COMMANDS.iter().filter(|spec| spec.name.starts_with(prefix)).collect()
}

/// The hint for the composer's text, while it is a command being typed.
pub fn hint(text: &str) -> Option<CommandHint> {
    let rest = text.strip_prefix('/')?;
    if rest.starts_with('/') || text.contains('\n') {
        return None;
    }
    match rest.split_once(char::is_whitespace) {
        None => {
            let found = matching(rest);
            let usage = found.iter().find(|spec| spec.name == rest).map(|spec| (spec.usage(), spec.help.to_owned()));
            Some(CommandHint { names: found.iter().map(|spec| format!("/{}", spec.name)).collect(), selected: 0, usage })
        }
        Some((name, _)) => {
            let spec = COMMANDS.iter().find(|spec| spec.name == name)?;
            Some(CommandHint { names: vec![format!("/{name}")], selected: 0, usage: Some((spec.usage(), spec.help.to_owned())) })
        }
    }
}

/// Tab on the composer's text: the completed text, when there is a
/// completion. A unique name completes with a space after it when the
/// command takes an argument; several complete to their common start, or
/// to the first when that is what is typed already.
pub fn complete(text: &str) -> Option<String> {
    let rest = text.strip_prefix('/')?;
    if rest.starts_with('/') || rest.contains(char::is_whitespace) {
        // The name is done: complete a choice of words.
        let (name, word) = rest.split_once(char::is_whitespace)?;
        let spec = COMMANDS.iter().find(|spec| spec.name == name)?;
        let Argument::Choice(words) = spec.argument else {
            return None;
        };
        let word = word.trim_start();
        let found: Vec<&&str> = words.iter().filter(|choice| choice.starts_with(word)).collect();
        let pick = found.first()?;
        return Some(format!("/{name} {pick}")).filter(|done| done != text);
    }
    let found = matching(rest);
    let first = found.first()?;
    if found.len() == 1 || found.iter().any(|spec| spec.name == rest) || common_start(&found).len() == rest.len() {
        let space = if first.argument == Argument::None { "" } else { " " };
        return Some(format!("/{}{space}", first.name)).filter(|done| done != text);
    }
    Some(format!("/{}", common_start(&found)))
}

fn common_start(specs: &[&CommandSpec]) -> String {
    let Some(first) = specs.first() else {
        return String::new();
    };
    let mut length = first.name.len();
    for spec in specs {
        length = length.min(first.name.bytes().zip(spec.name.bytes()).take_while(|(a, b)| a == b).count());
    }
    first.name[..length].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_literals_commands_and_mistakes() {
        assert_eq!(parse("hello"), Parsed::Text);
        assert_eq!(parse("//etc/hosts is a file"), Parsed::Literal("/etc/hosts is a file".to_owned()));
        assert_eq!(parse("/mute"), Parsed::Command(Command::Mute));
        assert_eq!(parse("/mute  "), Parsed::Command(Command::Mute));
        assert_eq!(parse("/find  kant pdf"), Parsed::Command(Command::Find(Some("kant pdf".to_owned()))));
        assert_eq!(parse("/file"), Parsed::Command(Command::File(None)));
        assert_eq!(parse("/file ~/a b.pdf"), Parsed::Command(Command::File(Some("~/a b.pdf".to_owned()))));
        assert_eq!(parse("/style minimal"), Parsed::Command(Command::Style(UiStyle::Minimal)));
        assert_eq!(parse("/keys vim"), Parsed::Command(Command::Keys(KeyMode::Vim)));
        assert_eq!(parse("/theme dark"), Parsed::Command(Command::Theme { dark: true }));
        assert_eq!(parse("/frobnicate"), Parsed::Unknown("frobnicate".to_owned()));
        assert_eq!(parse("/"), Parsed::Unknown(String::new()));
        assert!(matches!(parse("/connect"), Parsed::Invalid(_)));
        assert!(matches!(parse("/style pink"), Parsed::Invalid(_)));
        assert!(matches!(parse("/mute now"), Parsed::Invalid(_)));
        // Every command of the registry parses.
        for spec in COMMANDS {
            let text = match spec.argument {
                Argument::Required(_) => format!("/{} x", spec.name),
                Argument::Choice(words) => format!("/{} {}", spec.name, words[0]),
                _ => format!("/{}", spec.name),
            };
            assert!(matches!(parse(&text), Parsed::Command(_)), "{text}");
        }
    }

    #[test]
    fn tab_completes_names_and_choices() {
        // `/fi` matches file and find: their common start is what is typed, so the first is taken.
        assert_eq!(complete("/fi").as_deref(), Some("/file "));
        assert_eq!(complete("/mu").as_deref(), Some("/mute"));
        assert_eq!(complete("/u").as_deref(), Some("/unmute"));
        assert_eq!(complete("/st").as_deref(), Some("/style "));
        assert_eq!(complete("/style m").as_deref(), Some("/style minimal"));
        assert_eq!(complete("/mute"), None, "nothing left to complete");
        assert_eq!(complete("/zz"), None);
        assert_eq!(complete("hello"), None);
        assert_eq!(complete("//x"), None);
    }

    #[test]
    fn the_hint_line_lists_what_matches() {
        assert_eq!(hint("/fi").unwrap().names, ["/file", "/find"]);
        assert_eq!(hint("/").unwrap().names.len(), COMMANDS.len());
        assert!(hint("/find kant").unwrap().usage.is_some());
        assert_eq!(hint("hello"), None);
        assert_eq!(hint("//literal"), None);
    }

    #[test]
    fn commands_stand_for_existing_intents() {
        let chat = ChatRef::Direct(sx_domain::ContactId(7));
        let at = Situation { chat: Some(chat), selected: false };
        assert_eq!(Command::Mute.intents(at), [Intent::SetNotifications(chat, NotificationMode::Muted)]);
        assert_eq!(Command::Mute.intents(Situation { chat: None, selected: false }), []);
        assert_eq!(Command::Quote.intents(at), [Intent::Edit(TextEdit::Up), Intent::Message(MessageAction::Reply)]);
        assert_eq!(Command::Quote.intents(Situation { selected: true, ..at }), [Intent::Message(MessageAction::Reply)]);
        assert_eq!(Command::File(Some("/tmp/a".into())).intents(at), [Intent::ShowAttach, Intent::Paste("/tmp/a".into())]);
        assert_eq!(Command::Connect("simplex:/x".into()).intents(at), [Intent::ConnectVia("simplex:/x".into())]);
    }
}
