//! The views drawn into an in-memory terminal from the demo data.

use std::sync::Arc;

use ratatui::backend::TestBackend;
use ratatui::Terminal;
use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_presentation::files::{FolderEntry, Folders};
use caute_presentation::{ClockInfo, Focus, Intent, MessageAction, Presenter, ScriptIntent, SettingsIntent, SettingsPage, TextEdit};

use super::{draw, Hit, ViewState};
use crate::wrap::width;

struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    ui: Presenter,
    view: ViewState,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

/// A made-up home folder, so no test looks at the real one.
struct Tree;

impl Folders for Tree {
    fn list(&self, dir: &std::path::Path) -> Result<Vec<FolderEntry>, String> {
        let file = |name: &str, size| FolderEntry { name: name.into(), is_dir: false, size };
        let folder = |name: &str| FolderEntry { name: name.into(), is_dir: true, size: 0 };
        match dir.to_str() {
            Some("/home/u") => Ok(vec![folder("Downloads"), folder("Pictures"), file("notes.txt", 1200), file(".hidden", 1)]),
            Some("/home/u/Downloads") => Ok((1..=30).map(|n| file(&format!("report-{n:02}.pdf"), n * 100_000)).collect()),
            Some("/home/u/Pictures") => Ok(vec![file("日本の写真 🗻.jpg", 2_400_000)]),
            Some("/" | "/home") => Ok(vec![folder(if dir.parent().is_none() { "home" } else { "u" })]),
            _ => Err(format!("{} cannot be read", dir.display())),
        }
    }

    fn home(&self) -> std::path::PathBuf {
        "/home/u".into()
    }

    fn is_dir(&self, path: &std::path::Path) -> bool {
        self.list(path).is_ok()
    }

    fn is_file(&self, path: &std::path::Path) -> bool {
        path.parent().and_then(|dir| self.list(dir).ok()).is_some_and(|entries| {
            entries.iter().any(|entry| !entry.is_dir && Some(entry.name.as_str()) == path.file_name().and_then(|name| name.to_str()))
        })
    }
}

fn rig_with(backend: FakeBackend) -> Rig {
    let app = App::new(backend.ports());
    let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
    let mut ui = Presenter::new(Arc::clone(&app), clock, || {}).with_folders(Arc::new(Tree));
    ui.start();
    ui.wait_idle();
    Rig { backend, app, ui, view: ViewState::default() }
}

fn rig() -> Rig {
    rig_with(FakeBackend::seeded())
}

impl Rig {
    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    fn type_text(&mut self, text: &str) {
        self.act(Intent::Edit(TextEdit::Insert(text.into())));
    }

    /// The screen as lines of text, at a terminal size.
    fn screen(&mut self, columns: u16, rows: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(columns, rows)).unwrap();
        terminal.draw(|frame| draw(frame, &self.ui, &mut self.view)).unwrap();
        super::report_shown(&mut self.ui, &mut self.view);
        self.ui.wait_idle();
        let buffer = terminal.backend().buffer().clone();
        (0..rows)
            .map(|y| {
                // The cell after a wide character belongs to it and holds nothing.
                let mut line = String::new();
                let mut x = 0;
                while x < columns {
                    let symbol = buffer[(x, y)].symbol();
                    line.push_str(symbol);
                    x += (width(symbol) as u16).max(1);
                }
                line.trim_end().to_owned()
            })
            .collect()
    }

    fn text(&mut self, columns: u16, rows: u16) -> String {
        self.screen(columns, rows).join("\n")
    }

    fn select(&mut self, text: &str) {
        let id = self
            .ui
            .state()
            .open
            .as_ref()
            .and_then(|open| open.messages.iter().rev().find(|m| m.text.to_plain().contains(text)))
            .map(|m| m.id)
            .expect("the message is loaded");
        self.act(Intent::SelectMessage(id));
    }
}

// R5
#[test]
fn a_key_on_a_message_shows_who_reacted() {
    use crate::keys::{map_key, KeyAction, HELP};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut rig = rig();
    for (chat, name, asked) in [(ids::RUST, "carol", 1), (ids::BOB, "Bob", 1)] {
        let message = rig.backend.messages(chat).last().unwrap().id;
        rig.backend.set_reaction(chat, message, "🎉", 2, true).unwrap();
        rig.act(Intent::OpenChat(chat));
        rig.act(Intent::Focus(Focus::Conversation));
        rig.act(Intent::SelectMessage(message));
        let key = KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT);
        let KeyAction::Do(intent) = map_key(key, rig.ui.context()) else { panic!("R does nothing") };
        rig.act(intent);
        let screen = rig.text(100, 30);
        for words in ["Reactions", name, "You"] {
            assert!(screen.contains(words), "{words}: {screen}");
        }
        assert_eq!(rig.backend.reactors_asked(), asked, "a direct chat asks nothing");
        rig.act(Intent::Back);
    }
    assert!(HELP.iter().flat_map(|(_, keys)| *keys).any(|(keys, words)| keys.contains('R') && words.contains("who reacted")));
}

#[test]
fn the_passphrase_is_drawn_as_dots() {
    let mut rig = rig_with(FakeBackend::seeded().with_passphrase("right"));
    rig.type_text("hunter2");
    let screen = rig.text(80, 24);
    assert!(screen.contains("Type the passphrase") && screen.contains("> •••••••"));
    assert!(!screen.contains("hunter2"));
    rig.act(Intent::Activate);
    assert!(rig.text(80, 24).contains("Wrong passphrase"));
}

#[test]
fn the_upgrade_question_shows_what_will_change() {
    let mut rig = rig_with(FakeBackend::seeded().with_upgrade("m20261201_chat_relays"));
    let screen = rig.text(80, 24);
    assert!(screen.contains("must be upgraded") && screen.contains("m20261201_chat_relays"));
    assert!(screen.contains("y / Enter upgrade"));
}

#[test]
fn a_wide_terminal_shows_list_conversation_composer_and_status() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    let screen = rig.screen(110, 32);
    let all = screen.join("\n");
    assert!(screen[0].contains("Chats") && screen[0].contains("@ Bob"));
    assert!(all.contains("# Rust friends") && all.contains("wants to connect to you"));
    assert!(rig.text(110, 120).contains("──── Today ────"));
    assert!(all.contains("Are you coming on Friday?"));
    assert!(all.contains("minutes.pdf (215 KB) · not received yet  [o receive]"));
    assert!(all.contains("─ Send ─"));
    let status = screen.last().unwrap();
    assert!(status.contains("alice") && status.contains("unread") && status.contains("Enter send"));
    assert!(screen.iter().all(|line| width(line) <= 110));
}

#[test]
fn a_narrow_terminal_shows_one_pane_with_a_way_back() {
    let mut rig = rig();
    let list = rig.text(40, 24);
    assert!(list.contains("Chats") && list.contains("Rust friends") && !list.contains("No chat is open"));
    rig.act(Intent::OpenChat(ids::CAROL));
    let conversation = rig.screen(40, 24);
    assert!(conversation[0].starts_with(" ←  @ Carol"));
    assert!(!conversation.join("\n").contains("Rust friends"));
    assert_eq!(rig.view.hit(1, 0), Some(&Hit::Button(Intent::Focus(Focus::ChatList))));
    rig.act(Intent::Back);
    assert!(rig.text(40, 24).contains("Rust friends"));
}

#[test]
fn formats_are_drawn_and_secrets_show_only_when_selected() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    rig.act(Intent::Focus(Focus::Conversation));
    rig.select("door code");
    let shown = rig.text(110, 32);
    assert!(shown.contains("The door code is 4711"), "the selected message reveals its secret");
    rig.select("Formatting test");
    let hidden = rig.text(110, 32);
    assert!(hidden.contains("The door code is ••••") && !hidden.contains("4711"));
    assert!(hidden.contains("Formatting test: bold, italic, struck"), "markup characters are not drawn");
    assert!(hidden.contains("▌  Formatting test"), "the selected message is marked in the gutter");
}

#[test]
fn wide_characters_wrap_inside_the_pane() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    for columns in [40, 55, 80] {
        let screen = rig.screen(columns, 40);
        assert!(screen.iter().all(|line| width(line) <= columns as usize));
        let all: String = screen.join("");
        assert!(all.contains("日本語") && all.contains("🚀"));
    }
}

#[test]
fn a_running_transfer_draws_its_progress() {
    let mut rig = rig_with(FakeBackend::seeded().with_step(std::time::Duration::from_secs(3600)));
    rig.act(Intent::OpenChat(ids::BOB));
    rig.select("Minutes of the meeting");
    rig.act(Intent::Message(MessageAction::ReceiveFile));
    assert!(rig.text(110, 32).contains("minutes.pdf (215 KB) · waiting…  [x cancel]"));
    // The first step of the transfer, applied by hand: the backend holds it back for an hour.
    let step = rig.backend.drain().remove(0);
    rig.app.store().dispatch(&step);
    rig.ui.wait_idle();
    assert!(rig.text(110, 32).contains("███░░░░░░░ 30%"));
}

#[test]
fn layers_are_drawn_above_and_take_the_mouse() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    let _ = rig.text(110, 32);
    assert!(matches!(rig.view.hit(3, 4), Some(Hit::Chat(_))), "a chat row is under the pointer");

    rig.act(Intent::ShowChatMenu(Some(ids::BOB)));
    let screen = rig.text(110, 32);
    assert!(screen.contains("1 Open") && screen.contains("Delete contact…"));
    assert_eq!(rig.view.hit(3, 4), Some(&Hit::Outside), "below a layer nothing is clickable");
    let row = rig.screen(110, 32).iter().position(|line| line.contains("2 Mark unread")).unwrap() as u16;
    assert_eq!(rig.view.hit(55, row), Some(&Hit::LayerLine(1)));
    rig.act(Intent::Back);

    rig.act(Intent::ShowChatInfo(Some(ids::RUST)));
    let sheet = rig.text(110, 32);
    assert!(sheet.contains("Rust friends") && sheet.contains("Your role: admin") && sheet.contains("MEMBERS (5)"));
    rig.act(Intent::Back);

    rig.act(Intent::ShowHelp);
    let help = rig.text(110, 80);
    assert!(help.contains("CHAT LIST") && help.contains("Alt+Enter") && help.contains("quit"));
}

#[test]
fn the_composer_grows_with_the_text_and_shows_its_mode() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    rig.type_text("one");
    rig.act(Intent::Edit(TextEdit::Newline));
    rig.type_text("two");
    let screen = rig.screen(110, 32);
    assert!(screen[29].contains(" > one") && screen[30].contains("   two"));
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.act(Intent::Focus(Focus::Conversation));
    rig.select("Are you coming");
    rig.act(Intent::Message(MessageAction::Reply));
    let all = rig.text(110, 32);
    assert!(all.contains("┃ Reply to Bob: Are you coming on Friday?") && all.contains("Esc cancels"));
    rig.act(Intent::OpenChat(ids::NEWS));
    assert!(rig.text(110, 32).contains("Observers cannot send messages in this group."));
}

#[test]
fn a_tiny_terminal_says_so_instead_of_breaking() {
    let mut rig = rig();
    assert!(rig.text(20, 5).contains("too small"));
    for (columns, rows) in [(24, 8), (30, 9), (72, 10), (200, 60)] {
        rig.act(Intent::OpenChat(ids::BOB));
        rig.act(Intent::ShowHelp);
        let _ = rig.screen(columns, rows);
        rig.act(Intent::Back);
        rig.act(Intent::ShowNewChat);
        let _ = rig.screen(columns, rows);
        rig.act(Intent::Back);
        rig.act(Intent::ShowAttach);
        let _ = rig.screen(columns, rows);
        rig.act(Intent::Back);
        rig.act(Intent::Focus(Focus::ChatList));
        let _ = rig.screen(columns, rows);
    }
}

#[test]
fn a_new_database_asks_for_the_first_profile() {
    let mut rig = rig_with(FakeBackend::new());
    // No database yet: first the choice of a passphrase, typed twice.
    let first = rig.text(80, 24).replace(['│', '\n'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(first.contains("no chat database here yet") && first.contains("recommended") && first.contains("go on without"));
    rig.type_text("with space");
    rig.act(Intent::Activate);
    assert!(rig.text(80, 24).contains("without spaces"));
    rig.type_text("s3cret!");
    rig.act(Intent::Activate);
    let again = rig.text(80, 24);
    assert!(again.contains("once more") && !again.contains("s3cret"));
    rig.type_text("s3cret!");
    rig.act(Intent::Activate);
    rig.type_text("zoe");
    let screen = rig.text(80, 24);
    assert!(screen.contains("Create your profile") && screen.contains("Profile name") && screen.contains("> zoe"));
    assert!(screen.contains("[Enter] Create"));
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    assert!(rig.text(80, 24).contains("No chat is open."), "the main screen follows");
}

/// Every kind of screen and layer, to be drawn at many sizes.
fn every_state() -> Vec<(&'static str, Rig)> {
    let mut states: Vec<(&'static str, Rig)> = Vec::new();
    let mut add = |name: &'static str, setup: &dyn Fn(&mut Rig)| {
        let mut rig = rig();
        setup(&mut rig);
        states.push((name, rig));
    };
    add("list", &|_| {});
    add("list search", &|rig| {
        rig.act(Intent::StartListSearch);
        rig.type_text("日本語 search text that is rather long");
    });
    add("conversation", &|rig| {
        rig.act(Intent::OpenChat(ids::BOB));
        rig.act(Intent::Focus(Focus::Conversation));
        rig.select("Formatting test");
    });
    add("unread", &|rig| rig.act(Intent::OpenChat(ids::RUST)));
    add("composer", &|rig| {
        rig.act(Intent::OpenChat(ids::RUST));
        rig.type_text(&"wide 日本語 and 👩\u{200D}🚀 emoji, a long line that wraps. ".repeat(40));
        rig.act(Intent::Edit(TextEdit::Newline));
        rig.type_text("@bo");
    });
    add("reply with attachment", &|rig| {
        rig.act(Intent::OpenChat(ids::BOB));
        rig.act(Intent::Focus(Focus::Conversation));
        rig.select("Are you coming");
        rig.act(Intent::Message(MessageAction::Reply));
        rig.act(Intent::Paste("/home/u/notes.txt".into()));
        rig.act(Intent::ShowAttach);
        rig.act(Intent::Paste("/home/u/notes.txt".into()));
        rig.act(Intent::SetTimer(Some(3600)));
    });
    add("chat search", &|rig| {
        rig.act(Intent::OpenChat(ids::BOB));
        rig.act(Intent::StartChatSearch);
        rig.type_text("paper");
        rig.act(Intent::Activate);
    });
    add("observer", &|rig| rig.act(Intent::OpenChat(ids::NEWS)));
    add("menu", &|rig| rig.act(Intent::ShowChatMenu(Some(ids::RUST))));
    add("question", &|rig| rig.act(Intent::ConfirmRemoveChat(ids::CAROL, caute_application::usecases::chats::Removal::DeleteAndNotify)));
    add("quit question", &|rig| rig.act(Intent::ConfirmQuit));
    add("form", &|rig| {
        rig.act(Intent::ShowNewChat);
        rig.act(Intent::ShowNewGroup);
        rig.type_text("a group name that is much longer than any field will ever be wide");
    });
    add("sheet", &|rig| rig.act(Intent::ShowChatInfo(Some(ids::RUST))));
    add("picker", &|rig| {
        rig.act(Intent::ShowAddMember(caute_domain::GroupId(1)));
        rig.type_text("c");
    });
    add("profiles", &|rig| rig.act(Intent::ShowProfiles));
    add("settings", &|rig| rig.act(Intent::ShowSettings));
    add("files", &|rig| {
        rig.act(Intent::OpenChat(ids::NOTES));
        rig.act(Intent::ShowAttach);
        rig.act(Intent::Paste("/home/u/Downloads".into()));
        rig.act(Intent::Bottom);
    });
    add("files filter", &|rig| {
        rig.act(Intent::OpenChat(ids::NOTES));
        rig.act(Intent::ShowAttach);
        rig.type_text("no such entry anywhere");
    });
    add("path form", &|rig| {
        rig.act(Intent::OpenChat(ids::NOTES));
        rig.act(Intent::ShowAttach);
        rig.act(Intent::ShowPathForm);
    });
    add("help", &|rig| rig.act(Intent::ShowHelp));
    states.push(("unlock", rig_with(FakeBackend::seeded().with_passphrase("right"))));
    states.push(("upgrade", rig_with(FakeBackend::seeded().with_upgrade("m20261201_chat_relays and a rather long list of changes"))));
    states.push(("failed", rig_with(FakeBackend::seeded().with_open_failure("The database is newer than this program."))));
    states.push(("new database", rig_with(FakeBackend::new())));
    let mut first = rig_with(FakeBackend::new());
    first.act(Intent::Activate);
    states.push(("first profile", first));
    for page in [
        SettingsPage::OwnProfile,
        SettingsPage::Network,
        SettingsPage::NetworkStatistics,
        SettingsPage::Servers,
        SettingsPage::Conditions,
        SettingsPage::Privacy,
        SettingsPage::Database,
        SettingsPage::Console,
    ] {
        let mut rig = rig();
        rig.act(Intent::Settings(SettingsIntent::Show(page)));
        if page == SettingsPage::Console {
            rig.type_text("/version");
            rig.act(Intent::Activate);
        }
        states.push(("settings page", rig));
    }
    let mut preferences = rig();
    preferences.act(Intent::ShowChatPreferences(Some(ids::RUST)));
    states.push(("group preferences", preferences));
    let mut stopped = rig();
    stopped.act(Intent::Settings(SettingsIntent::StopChat));
    states.push(("stopped", stopped));
    states
}

#[test]
fn nothing_breaks_at_any_size_and_nothing_is_drawn_outside() {
    for (name, mut rig) in every_state() {
        let sizes = (1..=34u16).flat_map(|columns| (1..=13u16).map(move |rows| (columns, rows)));
        for (columns, rows) in sizes.chain([(60, 5), (71, 20), (72, 20), (120, 6), (250, 70), (20, 8), (20, 7), (19, 8)]) {
            let screen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rig.screen(columns, rows)))
                .unwrap_or_else(|_| panic!("drawing \"{name}\" at {columns}x{rows} panicked"));
            assert!(screen.iter().all(|line| width(line) <= columns as usize), "\"{name}\" at {columns}x{rows} is too wide");
            if columns < super::MIN_WIDTH || rows < super::MIN_HEIGHT {
                assert!(columns < 18 || screen.join("").contains("Terminal too small"), "\"{name}\" at {columns}x{rows}");
            }
        }
    }
}

#[test]
fn the_smallest_supported_terminal_is_usable() {
    let mut rig = rig();
    let list = rig.text(20, 8);
    assert!(list.contains("Chats") && list.contains("Bob"), "{list}");
    rig.act(Intent::OpenChat(ids::CAROL));
    rig.type_text("hi");
    let conversation = rig.text(20, 8);
    assert!(conversation.contains("Carol") && conversation.contains("> hi"), "{conversation}");
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    let menu = rig.text(20, 8);
    assert!(menu.contains("1 Open"), "{menu}");
    // A layer stays usable when the terminal shrinks and grows under it.
    for (columns, rows) in [(110, 32), (20, 8), (12, 4), (80, 24)] {
        let _ = rig.screen(columns, rows);
    }
    assert!(rig.text(80, 24).contains("Delete contact…"));
}

#[test]
fn a_dangerous_question_has_cancel_under_enter() {
    let mut rig = rig();
    rig.act(Intent::ConfirmRemoveChat(ids::CAROL, caute_application::usecases::chats::Removal::DeleteAndNotify));
    let screen = rig.screen(80, 24);
    let row = screen.iter().position(|line| line.contains(" Delete    Cancel ")).expect("the two buttons are drawn") as u16;
    assert!(screen[row as usize].contains("Tab, then Enter"));
    let column = screen[row as usize].find("Delete").unwrap() as u16;
    assert_eq!(rig.view.hit(column, row), Some(&Hit::LayerLine(0)), "a click on the button is an explicit yes");
    assert_eq!(rig.view.hit(column + 12, row), Some(&Hit::LayerLine(1)));
    rig.act(Intent::Activate);
    assert!(rig.ui.modals().is_empty() && rig.backend.chat(ids::CAROL).is_some(), "Enter was Cancel");
}

#[test]
fn the_file_browser_is_drawn_with_its_folder_and_keys() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::NOTES));
    rig.act(Intent::ShowAttach);
    let screen = rig.text(80, 24);
    assert!(screen.contains("Attach a file") && screen.contains("/home/u") && screen.contains("Filter: type to narrow"));
    assert!(screen.contains("▸ Downloads/") && screen.contains("notes.txt") && screen.contains("1.2 KB"));
    assert!(screen.contains("1 not shown") && !screen.contains(".hidden"));
    assert!(screen.contains("Tab type a path"));
    rig.act(Intent::Activate);
    // A long folder scrolls with the cursor and stays inside its box.
    rig.act(Intent::Bottom);
    let long = rig.screen(80, 16);
    assert!(long.join("\n").contains("report-30.pdf") && !long.join("\n").contains("report-01.pdf"));
    let row = long.iter().position(|line| line.contains("report-30.pdf")).unwrap() as u16;
    assert!(matches!(rig.view.hit(20, row), Some(Hit::LayerLine(30))), "row 30: after .. and twenty-nine files");
    rig.act(Intent::Paste("/home/u/Pictures".into()));
    assert!(rig.text(60, 16).contains("日本の写真 🗻.jpg"));
}

#[test]
fn a_chat_opens_at_its_unread_line_and_shows_where_it_is_scrolled() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::RUST));
    let screen = rig.screen(110, 32);
    let all = screen.join("\n");
    assert!(all.contains("──── ↓ 2 unread messages ────"), "{all}");
    assert!(all.contains("can you review my patch") && all.contains("Release notes are ready"));
    // The rail of the scroll bar is in the last column, with a thumb on it.
    let rail: String = screen[2..20].iter().filter_map(|line| line.chars().last()).collect();
    assert!(rail.contains('│') && screen.iter().any(|line| line.ends_with('┃')), "{rail}");
    // In a low window the unread line is at the top and the newest message below the fold.
    let mut rig = self::rig();
    rig.act(Intent::OpenChat(ids::RUST));
    let low = rig.screen(110, 10);
    assert!(low[2].contains("↓ 2 unread messages"), "{}", low.join("\n"));
    assert!(low.join("\n").contains("End: newest"));
}

#[test]
fn an_invitation_shows_its_button_in_the_conversation() {
    let mut rig = rig();
    let mut invited = rig.backend.chat(ids::OLD).unwrap();
    invited.kind = caute_domain::ChatKind::Group { my_role: caute_domain::Role::Member, member: false, invited: true, members: 3 };
    rig.app.store().dispatch(&caute_application::events::DomainEvent::ChatChanged(invited));
    rig.ui.wait_idle();
    let list = rig.text(110, 32);
    assert!(list.contains("+ Old project") && list.contains("you are invited to the group"));
    rig.act(Intent::OpenChat(ids::OLD));
    assert!(rig.text(110, 32).contains("1 Join"));
    rig.act(Intent::Back);
    let screen = rig.screen(110, 32);
    let row = screen.iter().position(|line| line.contains("Enter: Join this group")).expect("the button is drawn");
    let column = screen[row].find("Enter:").unwrap() as u16;
    assert_eq!(rig.view.hit(column, row as u16), Some(&Hit::Button(Intent::ShowJoinGroup(caute_domain::GroupId(3)))));
    assert!(screen.join("\n").contains("You are invited to this group. Join it to write here."));
}

#[test]
fn a_long_paste_stays_inside_the_composer() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    let paste = "pasted 日本語 text with 👩\u{200D}🚀 and 🇩🇪, and a tab\there.\r\n".repeat(300);
    rig.act(Intent::Focus(Focus::ChatList));
    rig.act(Intent::Paste(paste));
    for (columns, rows) in [(110, 32), (40, 12), (20, 8)] {
        let mut terminal = Terminal::new(TestBackend::new(columns, rows)).unwrap();
        terminal.draw(|frame| draw(frame, &rig.ui, &mut rig.view)).unwrap();
        let cursor = terminal.get_cursor_position().unwrap();
        assert!(cursor.x < columns && cursor.y < rows - 1, "the cursor is inside the composer at {columns}x{rows}");
        let screen = rig.screen(columns, rows);
        assert!(screen.iter().all(|line| width(line) <= columns as usize));
    }
    // Editing in the middle of it works on whole characters.
    for _ in 0..6 {
        rig.act(Intent::Edit(TextEdit::Left));
    }
    rig.act(Intent::Edit(TextEdit::Backspace));
    rig.act(Intent::Edit(TextEdit::WordLeft));
    rig.act(Intent::Edit(TextEdit::WordLeft));
    rig.act(Intent::Edit(TextEdit::Backspace));
    rig.act(Intent::Edit(TextEdit::Backspace));
    let text = rig.ui.composer().unwrap().text;
    assert!(text.ends_with("and 🇩🇪, ana tabhere.\n"), "{:?}", &text[text.len() - 40..]);
    assert_eq!(text.matches('\n').count(), 300, "what was pasted is kept as it was");
}

#[test]
fn scripts_are_listed_run_and_taken_back() {
    let mut rig = rig_with(FakeBackend::seeded().with_text_script("upper", str::to_uppercase));
    rig.act(Intent::OpenChat(ids::BOB));
    rig.act(Intent::Focus(Focus::Composer));
    rig.type_text("see you");
    rig.act(Intent::Scripts(ScriptIntent::ShowList));
    assert!(rig.text(110, 32).contains("Run a script"));
    rig.backend.hold_scripts();
    rig.act(Intent::Pick(0));
    for (columns, rows) in [(110, 32), (60, 16)] {
        assert!(rig.text(columns, rows).contains("running “upper”"), "at {columns}x{rows}");
    }
    rig.backend.release_scripts();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while rig.ui.status().running.is_some() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(1));
        rig.ui.sync();
    }
    assert!(rig.text(110, 32).contains("SEE YOU"));
    rig.act(Intent::Scripts(ScriptIntent::ShowList));
    assert!(rig.text(110, 32).contains("Undo “upper”"));
    rig.act(Intent::Pick(0));
    assert!(rig.text(110, 32).contains("see you"));
}

#[test]
fn a_folder_without_scripts_is_explained_line_by_line() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    rig.act(Intent::Scripts(ScriptIntent::ShowList));
    let screen = rig.screen(110, 40);
    let at = screen.iter().position(|line| line.contains("#!/bin/sh")).expect("the example");
    assert!(screen[at + 1].contains("tr a-z A-Z"), "on a line of its own: {:?}", screen[at + 1]);
}

#[test]
fn without_colours_nothing_is_coloured() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::BOB));
    rig.act(Intent::ShowChatMenu(Some(ids::BOB)));
    crate::theme::set_monochrome(true);
    let mut terminal = Terminal::new(TestBackend::new(110, 32)).unwrap();
    terminal.draw(|frame| draw(frame, &rig.ui, &mut rig.view)).unwrap();
    crate::theme::set_monochrome(false);
    let buffer = terminal.backend().buffer();
    assert!(buffer.content.iter().all(|cell| cell.fg == ratatui::style::Color::Reset && cell.bg == ratatui::style::Color::Reset));
    assert!(buffer.content.iter().any(|cell| cell.modifier.contains(ratatui::style::Modifier::REVERSED)), "selections are still marked");
}

#[test]
fn messages_are_read_as_they_are_drawn_not_as_they_are_loaded() {
    let mut rig = rig();
    for n in 0..120 {
        rig.backend.receive_text(ids::CAROL, &format!("unread {n}")).unwrap();
    }
    let unread = |rig: &Rig| rig.ui.chat_list().rows.iter().find(|r| r.chat == ids::CAROL).map(|r| r.unread).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while unread(&rig) != 120 {
        assert!(std::time::Instant::now() < deadline, "the messages did not arrive");
        std::thread::sleep(std::time::Duration::from_millis(5));
        rig.ui.wait_idle();
    }
    rig.act(Intent::OpenChat(ids::CAROL));
    assert_eq!(unread(&rig), 120, "opening reads nothing");
    let _ = rig.text(110, 24);
    let after_one_screen = unread(&rig);
    assert!(after_one_screen < 120 && after_one_screen > 90, "one screen of messages is read: {after_one_screen}");
    // Reading on, screen by screen, counts down to the end.
    let mut last = after_one_screen;
    for _ in 0..80 {
        // As the page-down key does in `run`: the view scrolls, then draws.
        let scroll = &mut rig.view.conversation;
        scroll.from_bottom = scroll.from_bottom.saturating_sub(scroll.height.saturating_sub(2).max(1));
        let _ = rig.text(110, 24);
        if std::mem::take(&mut rig.view.want_newer) {
            rig.act(Intent::LoadNewer);
            let _ = rig.text(110, 24);
        }
        let now = unread(&rig);
        assert!(now <= last);
        last = now;
        if now == 0 {
            break;
        }
    }
    assert_eq!(last, 0, "scrolling to the end reads everything");
}

/// A long member name keeps both ends when the pane is narrow, and a
/// message that could not be sent shows `!` and offers "Send again".
#[test]
fn long_names_are_cut_in_the_middle_and_a_failed_message_offers_sending_again() {
    use caute_application::events::DomainEvent;
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::RUST));
    let mut long = rig.backend.messages(ids::RUST).into_iter().last().unwrap();
    long.id = caute_domain::MessageId(70_001);
    long.sender = caute_domain::Sender::Member { id: caute_domain::MemberId(70_001), name: "alexander-pavlovsky-the-younger-of-the-reading-group-from-tallinn".into(), role: caute_domain::Role::Member };
    long.text = caute_domain::FormattedText::plain("notes, anyone?");
    long.file = None;
    long.content = caute_domain::Content::Text;
    rig.backend.push(DomainEvent::MessagesAdded { chat: ids::RUST, messages: vec![long] });
    let mut mine = rig.backend.messages(ids::RUST).into_iter().find(|m| m.sender == caute_domain::Sender::Me).unwrap();
    mine.delivery = caute_domain::Delivery::Failed("no server".into());
    mine.file = None;
    mine.content = caute_domain::Content::Text;
    let failed = mine.id;
    rig.backend.push(DomainEvent::MessageChanged { chat: ids::RUST, message: mine });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let screen = loop {
        rig.ui.wait_idle();
        rig.ui.sync();
        let screen = rig.text(60, 200);
        if screen.contains("notes, anyone?") && screen.contains("! no server") {
            break screen;
        }
        assert!(std::time::Instant::now() < deadline, "{screen}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert!(!screen.contains("alexander-pavlovsky-the-younger-of-the-reading-group-from-tallinn"), "too long for the pane: cut");
    let line = screen.lines().find(|line| line.contains("alexander-pav")).expect("the name, cut");
    assert!(line.contains('…') && line.trim_end().ends_with("from-tallinn"), "both ends kept: {line}");
    rig.act(Intent::SelectMessage(failed));
    rig.act(Intent::ShowMessageMenu);
    assert!(rig.text(60, 200).contains("Send again"));
}

// review shell.rs:1212, the same in this client
#[test]
fn a_message_gone_to_again_is_brought_back_into_view() {
    let mut rig = rig();
    let mut first = None;
    for n in 0..60 {
        let sent = rig.backend.receive_text(ids::CAROL, &format!("Line number {n}")).expect("received");
        first.get_or_insert(sent.id);
    }
    rig.act(Intent::OpenChat(ids::CAROL));
    rig.screen(100, 30);
    let target = Intent::JumpTo(first.expect("a message"));
    rig.act(target.clone());
    assert!(rig.ui.take_jump());
    assert!(rig.text(100, 30).contains("Line number 0"));
    rig.view.conversation.from_bottom = 0;
    assert!(!rig.text(100, 30).contains("Line number 0"));
    rig.act(target);
    if rig.ui.take_jump() {
        rig.view.show_selected();
    }
    assert!(rig.text(100, 30).contains("Line number 0"));
}
