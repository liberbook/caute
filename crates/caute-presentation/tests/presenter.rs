//! The view models driven as a front end would: intents in, drawable state out,
//! against the in-memory backend.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::{ids, FakeBackend};
use caute_application::usecases::groups::MemberAction as Managing;
use caute_application::App;
use caute_domain::{ChatRef, GroupId, MessageId, NotificationMode, Role, Sender, TransferState};
use caute_presentation::chat_list::{ChatFilter, ChatIcon, RowMark};
use caute_presentation::files::{BrowsePurpose, BrowseRowKind, FileBrowser, FolderEntry, Folders};
use caute_presentation::conversation::{ConversationView, DeliveryMark, FileStage, MessageRow, Row, UnreadRule};
use caute_presentation::modal::{Form, Menu, Sheet, SheetKind, SheetLine};
use caute_presentation::{
    AppearanceIntent, ClockInfo, Context, Focus, Intent, MessageAction, Modal, Presenter, Screen, SettingsIntent, SettingsPage, TextEdit,
    UnlockStage,
};

struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    ui: Presenter,
    wakes: Arc<AtomicU32>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

fn clock() -> ClockInfo {
    ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None }
}

/// A made-up file system, so the file browser is tested without touching the disk.
struct Tree;

const TREE: &[(&str, &[(&str, u64)])] = &[
    ("/", &[("home/", 0), ("pictures/", 0), ("data/", 0)]),
    ("/home", &[("u/", 0)]),
    ("/home/u", &[("Downloads/", 0), (".config/", 0), ("notes.txt", 12)]),
    ("/home/u/Downloads", &[("old.pdf", 2048)]),
    ("/home/u/.config", &[]),
    ("/pictures", &[("cat.png", 300_000), ("dog.jpg", 1_500_000)]),
    ("/data", &[]),
];

impl Folders for Tree {
    fn list(&self, dir: &std::path::Path) -> Result<Vec<FolderEntry>, String> {
        let entries = TREE.iter().find(|(path, _)| std::path::Path::new(path) == dir).ok_or("no such folder")?.1;
        Ok(entries
            .iter()
            .map(|(name, size)| FolderEntry { name: name.trim_end_matches('/').to_owned(), is_dir: name.ends_with('/'), size: *size })
            .collect())
    }

    fn home(&self) -> std::path::PathBuf {
        "/home/u".into()
    }

    fn is_dir(&self, path: &std::path::Path) -> bool {
        TREE.iter().any(|(dir, _)| std::path::Path::new(dir) == path)
    }

    fn is_file(&self, path: &std::path::Path) -> bool {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        self.list(dir).is_ok_and(|entries| entries.iter().any(|entry| !entry.is_dir && *entry.name == *name))
    }
}

fn rig_with(backend: FakeBackend) -> Rig {
    let app = App::new(backend.ports());
    let wakes = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&wakes);
    let mut ui = Presenter::new(Arc::clone(&app), clock(), move || {
        counter.fetch_add(1, Ordering::Relaxed);
    })
    .with_folders(Arc::new(Tree));
    ui.start();
    ui.wait_idle();
    Rig { backend, app, ui, wakes }
}

/// The seeded data, unlocked and on the main screen.
fn rig() -> Rig {
    let rig = rig_with(FakeBackend::seeded());
    assert_eq!(rig.ui.screen(), Screen::Main);
    rig
}

impl Rig {
    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    fn type_text(&mut self, text: &str) {
        self.act(Intent::Edit(TextEdit::Insert(text.into())));
    }

    /// Reports every row of the open conversation as on screen, as a front
    /// end that shows the whole of it would.
    fn show_all(&mut self) {
        self.ui.rows_shown(0..usize::MAX);
        self.ui.wait_idle();
    }

    /// Waits for something that comes through the event pump. Meanwhile the
    /// whole conversation counts as shown, as on a tall screen.
    fn until(&mut self, what: impl Fn(&Presenter) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.ui.wait_idle();
            self.show_all();
            if what(&self.ui) {
                return;
            }
            assert!(Instant::now() < deadline, "the view models did not get there in time");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn open(&mut self, chat: ChatRef) {
        self.act(Intent::OpenChat(chat));
        assert_eq!(self.ui.conversation().map(|c| c.chat), Some(chat));
    }

    fn conversation(&self) -> ConversationView {
        self.ui.conversation().expect("a conversation is open")
    }

    fn messages(&self) -> Vec<MessageRow> {
        self.conversation()
            .rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Message(message) => Some(message),
                Row::Day(_) | Row::Unread(_) => None,
            })
            .collect()
    }

    fn message(&self, text: &str) -> MessageRow {
        self.messages().into_iter().rev().find(|m| m.text.to_plain().contains(text)).expect("the message is loaded")
    }

    fn select(&mut self, text: &str) -> MessageId {
        let id = self.message(text).id;
        self.act(Intent::SelectMessage(id));
        id
    }

    fn menu(&self) -> Menu {
        match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.clone(),
            other => panic!("expected a menu, found {other:?}"),
        }
    }

    fn sheet(&self) -> Sheet {
        match self.ui.modals().last() {
            Some(Modal::Sheet(sheet)) => sheet.clone(),
            other => panic!("expected a sheet, found {other:?}"),
        }
    }

    fn form(&self) -> Form {
        match self.ui.modals().last() {
            Some(Modal::Form(form)) => form.clone(),
            other => panic!("expected a form, found {other:?}"),
        }
    }

    /// Activates the menu item or sheet line with this label.
    fn pick(&mut self, label: &str) {
        let index = match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.items.iter().position(|item| item.label.starts_with(label)),
            Some(Modal::Sheet(sheet)) => sheet.lines.iter().position(|line| match line {
                SheetLine::Action { label: l, .. } | SheetLine::Toggle { label: l, .. } => l.starts_with(label),
                SheetLine::Person { name, intent: Some(_), .. } => name.starts_with(label),
                _ => false,
            }),
            other => panic!("nothing to pick from: {other:?}"),
        };
        let index = index.unwrap_or_else(|| panic!("no item \"{label}\" in {:?}", self.ui.modals().last()));
        self.act(Intent::Pick(index));
    }

    /// Agrees to the open question, as a click on its confirming button does.
    fn confirm(&mut self) {
        assert!(matches!(self.ui.modals().last(), Some(Modal::Confirm(_))), "expected a question, found {:?}", self.ui.modals().last());
        self.act(Intent::Pick(0));
    }

    fn question(&self) -> caute_presentation::modal::Confirm {
        match self.ui.modals().last() {
            Some(Modal::Confirm(confirm)) => confirm.clone(),
            other => panic!("expected a question, found {other:?}"),
        }
    }

    fn browser(&self) -> FileBrowser {
        match self.ui.modals().last() {
            Some(Modal::Files(browser)) => browser.clone(),
            other => panic!("expected the file browser, found {other:?}"),
        }
    }

    fn notice(&self) -> String {
        self.ui.status().notice.unwrap_or_default()
    }

    fn fact(&self, label: &str) -> Option<String> {
        self.sheet().lines.into_iter().find_map(|line| match line {
            SheetLine::Fact { label: l, value } if l == label => Some(value),
            // A person's line reads as a fact: the name and what they are.
            SheetLine::Person { name, hint, .. } if name == label => Some(hint),
            _ => None,
        })
    }
}

fn labels(menu: &Menu) -> Vec<&str> {
    menu.items.iter().map(|item| item.label.as_str()).collect()
}

// ---------------------------------------------------------------- unlock

#[test]
fn a_passphrase_is_asked_for_checked_and_never_shown() {
    let mut rig = rig_with(FakeBackend::seeded().with_passphrase("right"));
    let Screen::Unlock(view) = rig.ui.screen() else { panic!("locked") };
    assert_eq!(view.stage, UnlockStage::Prompt, "the silent first try is not a wrong passphrase");
    assert_eq!(rig.ui.context(), Context::Unlock);
    assert!(rig.ui.context().takes_text());

    rig.type_text("wrong");
    let Screen::Unlock(view) = rig.ui.screen() else { panic!("locked") };
    assert_eq!((view.typed, view.cursor), (5, 5));
    rig.act(Intent::Activate);
    let Screen::Unlock(view) = rig.ui.screen() else { panic!("locked") };
    assert_eq!((view.stage, view.typed), (UnlockStage::WrongPassphrase, 0));

    rig.type_text("right");
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.screen(), Screen::Main);
    assert_eq!(rig.ui.context(), Context::ChatList);
    assert_eq!(rig.ui.status().profile, "alice");
}

#[test]
fn an_upgrade_is_confirmed_with_its_details_or_declined() {
    let mut rig = rig_with(FakeBackend::seeded().with_upgrade("m20261201_chat_relays"));
    let Screen::Unlock(view) = rig.ui.screen() else { panic!("locked") };
    assert_eq!(view.stage, UnlockStage::Upgrade { details: "m20261201_chat_relays".into() });
    assert_eq!(rig.ui.context(), Context::UpgradeQuestion);
    assert!(!rig.backend.is_open());
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.screen(), Screen::Main);

    let mut declined = rig_with(FakeBackend::seeded().with_upgrade("x"));
    declined.act(Intent::Back);
    assert!(declined.ui.should_quit() && !declined.backend.is_open());
}

#[test]
fn a_failure_is_shown_with_its_reason() {
    let mut rig = rig_with(FakeBackend::seeded().held_by("SimpleX Chat"));
    let Screen::Unlock(view) = rig.ui.screen() else { panic!("locked") };
    assert!(matches!(view.stage, UnlockStage::Failed { reason } if reason.contains("SimpleX Chat")));
    assert_eq!(rig.ui.context(), Context::Failed);
    rig.act(Intent::Back);
    assert!(rig.ui.should_quit());
}

#[test]
fn the_first_profile_is_created_on_a_new_database() {
    let mut rig = rig_with(FakeBackend::new());
    // No database yet: an empty passphrase field goes on without encryption.
    let Screen::Unlock(view) = rig.ui.screen() else { panic!("the choice of a passphrase comes first") };
    assert_eq!(view.stage, UnlockStage::NewDatabase { repeat: false, problem: None });
    rig.act(Intent::Activate);
    let Screen::FirstProfile(form) = rig.ui.screen() else { panic!("no profile yet") };
    assert_eq!(form.fields.len(), 2);
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    assert!(rig.notice().contains("needs a name"));
    rig.type_text("zoe");
    rig.act(Intent::Activate);
    rig.type_text("Zoe Z");
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.screen(), Screen::Main);
    assert_eq!(rig.ui.status().profile, "zoe");
    assert_eq!(rig.ui.chat_list().rows.len(), 1);
}

// ---------------------------------------------------------------- chat list

#[test]
fn rows_show_every_kind_of_chat_as_the_classic_app_does() {
    let rig = rig();
    let list = rig.ui.chat_list();
    assert_eq!(list.rows.len(), 9);
    assert_eq!(list.selected, Some(0));
    let row = |chat: ChatRef| list.rows.iter().find(|r| r.chat == chat).unwrap().clone();

    let rust = row(ids::RUST);
    assert_eq!((rust.icon, rust.title.as_str(), rust.unread), (ChatIcon::Group, "Rust friends", 2));
    assert!(rust.mention && rust.attention);
    assert_eq!(rust.preview, "carol: Release notes are ready, see the wiki.");
    assert_eq!(rust.time, "11:52");

    let bob = row(ids::BOB);
    assert!(bob.favorite && bob.unread == 2 && bob.tags == ["👋"]);
    assert_eq!(bob.preview, "Are you coming on Friday?");

    let request = row(ids::REQUEST);
    assert_eq!((request.icon, request.preview.as_str()), (ChatIcon::Request, "wants to connect to you"));
    let pending = row(ids::PENDING);
    assert_eq!(pending.icon, ChatIcon::Connection);
    assert_eq!((pending.title.as_str(), pending.preview.as_str()), ("One-time invitation", "you shared a one-time link"));
    assert_eq!(row(ids::MALLORY).icon, ChatIcon::ContactPending);
    assert_eq!(row(ids::MALLORY).preview, "not connected yet");
    assert!(row(ids::NEWS).muted);
    assert_eq!(row(ids::OLD).icon, ChatIcon::GroupInactive);
    assert_eq!(row(ids::OLD).time, "11 Nov");
    assert_eq!(row(ids::CAROL).time, "Yesterday");
    assert_eq!(row(ids::NOTES).icon, ChatIcon::Notes);
    assert_eq!(rig.ui.status().unread, 4, "muted chats do not count");
}

#[test]
fn search_filters_and_tags_narrow_the_list() {
    let mut rig = rig();
    rig.act(Intent::StartListSearch);
    assert_eq!(rig.ui.context(), Context::ListSearch);
    rig.type_text("ol");
    let list = rig.ui.chat_list();
    let titles: Vec<_> = list.rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["Carol", "Old project"]);
    assert_eq!(list.search, Some(("ol".into(), 2)));
    rig.act(Intent::Edit(TextEdit::Down));
    assert_eq!(rig.ui.chat_list().selected, Some(1));
    rig.act(Intent::Back);
    assert_eq!(rig.ui.chat_list().rows.len(), 9);

    rig.act(Intent::ToggleUnreadFilter);
    let unread: Vec<_> = rig.ui.chat_list().rows.iter().map(|r| r.chat).collect();
    assert_eq!(unread, [ids::RUST, ids::BOB]);
    rig.act(Intent::ToggleFavoritesFilter);
    assert_eq!(rig.ui.chat_list().rows.len(), 1);
    rig.act(Intent::ClearFilters);

    rig.act(Intent::CycleTagFilter);
    let friends: Vec<_> = rig.ui.chat_list().rows.iter().map(|r| r.chat).collect();
    assert_eq!(friends, [ids::BOB, ids::CAROL]);
    assert!(rig.ui.chat_list().chips.iter().any(|chip| chip.active && chip.label == "👋 Friends"));
    rig.act(Intent::CycleTagFilter);
    assert_eq!(rig.ui.chat_list().rows.len(), 1);
    rig.act(Intent::CycleTagFilter);
    assert_eq!(rig.ui.chat_list().rows.len(), 9);

    rig.act(Intent::StartListSearch);
    rig.type_text("zzz");
    let list = rig.ui.chat_list();
    assert!(list.rows.is_empty() && list.selected.is_none());
    assert_eq!(list.empty, "No chats match the filter.");
}

#[test]
fn the_cursor_moves_and_enter_opens() {
    let mut rig = rig();
    rig.act(Intent::Down);
    rig.act(Intent::Down);
    rig.act(Intent::Up);
    let list = rig.ui.chat_list();
    assert_eq!(list.selected, Some(1));
    assert_eq!(list.rows[1].chat, ids::BOB);
    rig.act(Intent::Bottom);
    assert_eq!(rig.ui.chat_list().selected, Some(8));
    rig.act(Intent::PageUp);
    assert_eq!(rig.ui.chat_list().selected, Some(0));
    rig.act(Intent::Down);
    rig.act(Intent::Activate);
    let conversation = rig.conversation();
    assert_eq!((conversation.chat, conversation.title.as_str()), (ids::BOB, "Bob"));
    assert_eq!(rig.ui.focus(), Focus::Composer);
    let bob = |rig: &Rig| rig.ui.chat_list().rows.iter().find(|r| r.chat == ids::BOB).cloned().unwrap();
    assert!(bob(&rig).open && bob(&rig).unread == 2, "opening reads nothing");
    rig.show_all();
    assert_eq!(bob(&rig).unread, 0, "what is shown is read");
}

#[test]
fn chat_settings_are_changed_from_the_row_menu() {
    let mut rig = rig();
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    let menu = rig.menu();
    assert!(labels(&menu).contains(&"Add to favourites") && labels(&menu).contains(&"Mark unread"));
    assert!(!labels(&menu).contains(&"Notifications: mentions only"), "mentions exist in groups only");
    rig.pick("Add to favourites");
    assert!(rig.ui.modals().is_empty());
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    rig.pick("Mark unread");
    rig.act(Intent::SetNotifications(ids::CAROL, NotificationMode::Muted));
    let list = rig.ui.chat_list();
    let carol = list.rows.iter().find(|r| r.chat == ids::CAROL).unwrap();
    assert!(carol.favorite && carol.attention && carol.muted && carol.unread == 0);

    rig.act(Intent::ShowChatMenu(Some(ids::RUST)));
    assert!(labels(&rig.menu()).contains(&"Notifications: mentions only"));
    assert!(labels(&rig.menu()).contains(&"Leave group…"));
    rig.act(Intent::Back);
    rig.act(Intent::ShowChatMenu(Some(ids::OLD)));
    assert!(labels(&rig.menu()).contains(&"Delete group…") && !labels(&rig.menu()).contains(&"Leave group…"));
}

#[test]
fn tags_are_toggled_created_and_deleted() {
    let mut rig = rig();
    rig.act(Intent::ShowTags(ids::CAROL));
    let sheet = rig.sheet();
    assert_eq!(sheet.title, "Tags of Carol");
    assert!(matches!(&sheet.lines[0], SheetLine::Toggle { label, on: true, .. } if label == "👋 Friends"));
    rig.pick("👋 Friends");
    assert!(matches!(&rig.sheet().lines[0], SheetLine::Toggle { on: false, .. }));
    assert_eq!(rig.backend.chat(ids::CAROL).unwrap().tags.len(), 1);

    rig.pick("New tag");
    rig.type_text("Family");
    rig.act(Intent::Activate);
    rig.type_text("🏠");
    rig.act(Intent::Activate);
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Toggle { label, .. } if label == "🏠 Family")));
    rig.pick("Delete \"Work\"");
    assert_eq!(rig.question().text, "One chat has this tag. The chat itself stays.");
    rig.confirm();
    assert_eq!(rig.ui.state().tags.len(), 2);
    assert!(rig.backend.chat(ids::CAROL).unwrap().tags.is_empty());
}

#[test]
fn a_request_is_answered_and_a_pending_connection_shows_its_link() {
    let mut rig = rig();
    rig.act(Intent::OpenChat(ids::REQUEST));
    assert_eq!(labels(&rig.menu()), ["Accept", "Accept incognito", "Reject…"]);
    // The request is shown behind the question (with its message, when it has one), but nothing is written there.
    assert!(rig.ui.composer().is_none() && rig.ui.focus() == Focus::ChatList);
    rig.pick("Accept");
    assert!(rig.notice().contains("accepted"));
    rig.until(|ui| ui.chat_list().rows.iter().any(|r| r.title == "Dave" && r.icon == ChatIcon::Contact));
    assert!(rig.ui.chat_list().rows.iter().all(|r| r.chat != ids::REQUEST));

    rig.act(Intent::OpenChat(ids::PENDING));
    let sheet = rig.sheet();
    assert!(matches!(sheet.kind, SheetKind::Connection { .. }));
    assert!(rig.fact("Link").unwrap().starts_with("https://simplex.chat/invitation"));
    rig.pick("Copy the link");
    assert_eq!(rig.notice(), "Copied.");
    assert!(rig.backend.clipboard_text().unwrap().contains("invitation"));
    rig.pick("Delete this connection");
    assert_eq!(rig.question().text, "The contact you shared this link with will NOT be able to connect!");
    rig.confirm();
    assert!(rig.ui.modals().is_empty());
    assert!(rig.ui.chat_list().rows.iter().all(|r| r.chat != ids::PENDING));
}

#[test]
fn clearing_and_deleting_a_chat_ask_first() {
    let mut rig = rig();
    rig.open(ids::CAROL);
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    rig.pick("Clear chat");
    assert!(matches!(rig.ui.modals().last(), Some(Modal::Confirm(c)) if c.danger && c.title.contains("Carol")));
    rig.act(Intent::Back);
    assert_eq!(rig.messages().len(), 2, "declined: nothing happened");
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    rig.pick("Clear chat");
    rig.act(Intent::Activate);
    assert_eq!(rig.messages().len(), 2, "Enter on a dangerous question is Cancel");
    assert!(rig.ui.modals().is_empty());
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    rig.pick("Clear chat");
    rig.act(Intent::Answer(true));
    assert!(!rig.question().confirm_focused && rig.messages().len() == 2, "a typed y agrees to nothing dangerous");
    rig.act(Intent::FocusNext);
    rig.act(Intent::Answer(true));
    assert!(rig.messages().is_empty(), "with the focus on the button, y is as good as Enter");
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    rig.pick("Delete contact");
    rig.act(Intent::FocusNext);
    rig.act(Intent::Activate);
    assert!(rig.ui.conversation().is_none());
    assert_eq!(rig.ui.focus(), Focus::ChatList);
    assert!(rig.backend.chat(ids::CAROL).is_none());
}

// ---------------------------------------------------------------- conversation

#[test]
fn messages_become_rows_with_days_marks_and_files() {
    let mut rig = rig();
    rig.open(ids::BOB);
    let view = rig.conversation();
    assert!(view.selected.is_none() && !view.loading && !view.reached_start);
    let days: Vec<_> = view.rows.iter().filter_map(|r| if let Row::Day(d) = r { Some(d.label.as_str()) } else { None }).collect();
    assert_eq!(days, ["Yesterday", "Today"]);
    // A page before the first unread message and the two unread ones.
    assert_eq!(rig.messages().len(), 52);

    let reply = rig.message("Here it is.");
    assert!(reply.mine && reply.delivery == DeliveryMark::Delivered);
    let quote = reply.quote.unwrap();
    assert_eq!((quote.author.as_str(), quote.target.is_some()), ("Bob", true));
    assert!(rig.message("section 3").edited);
    assert_eq!(rig.message("Ignore my last").deleted.as_deref(), Some("deleted"));
    assert!(rig.message("Carol asked me").forwarded);
    assert_eq!(rig.message("will disappear").timed.as_deref(), Some("1h"));
    assert_eq!(rig.message("That was quick").reactions[0].emoji, "👍");
    assert!(rig.message("Read this").link.is_some());

    let offer = rig.message("Minutes of the meeting").file.unwrap();
    assert_eq!((offer.name.as_str(), offer.size.as_str(), offer.stage.clone()), ("minutes.pdf", "215 KB", FileStage::Offered));
    assert_eq!(offer.actions, [MessageAction::ReceiveFile]);
    let photo = rig.message("tomatoes, as promised").file.unwrap();
    assert_eq!(photo.actions, [MessageAction::OpenFile, MessageAction::SaveFile]);
    assert_eq!(photo.media, caute_presentation::conversation::Media::Image);
}

#[test]
fn group_rows_name_the_sender_once_per_run() {
    let mut rig = rig();
    rig.open(ids::RUST);
    let view = rig.conversation();
    assert_eq!(view.subtitle, "5 members · you are admin");
    let messages = rig.messages();
    let tail: Vec<_> = messages[messages.len() - 3..].iter().map(|m| m.sender.as_deref()).collect();
    assert_eq!(tail, [Some("frank"), Some("bob"), Some("carol")]);
    assert!(rig.message("Noted, thanks").sender.is_none(), "own messages carry no name");
    assert!(rig.message("review my patch").mentions_me);
}

#[test]
fn actions_follow_the_domain_rules() {
    use MessageAction::*;
    let mut rig = rig();
    rig.open(ids::BOB);
    assert_eq!(
        rig.message("Lovely").actions,
        [Reply, React, Edit, Copy, Forward, Info, Select, DeleteForMe, DeleteForEveryone],
        "an own message"
    );
    assert_eq!(
        rig.message("Are you coming").actions,
        [Reply, React, Copy, Forward, Info, Select, DeleteForMe],
        "a received message is neither edited nor deleted for everyone"
    );
    assert_eq!(rig.message("Ignore my last").actions, [Info, Select, DeleteForMe], "a deleted message");
    assert!(rig.message("Here it is.").actions.contains(&ShowQuoted));
    assert!(rig.message("Read this").actions.contains(&OpenLink));

    rig.open(ids::RUST);
    assert!(rig.message("cheap coins").actions.contains(&Moderate), "an admin moderates an observer");
    assert!(!rig.message("Release notes").actions.contains(&Moderate), "but not the owner");
    assert!(!rig.message("Noted, thanks").actions.contains(&Moderate), "own messages are deleted, not moderated");

    rig.open(ids::NEWS);
    let news = rig.message("Version 7.1").actions;
    assert!(!news.contains(&Reply) && !news.contains(&Moderate) && news.contains(&Forward), "an observer cannot write");
    let composer = rig.ui.composer().unwrap();
    assert!(composer.disabled.unwrap().contains("Observers"));
    assert_eq!(rig.ui.focus(), Focus::Conversation);
}

#[test]
fn the_selection_scrolls_back_and_loads_older_pages() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.act(Intent::Focus(Focus::Conversation));
    rig.act(Intent::Up);
    let view = rig.conversation();
    assert_eq!(view.selected, Some(view.rows.len() - 1), "up from the end selects the newest message");
    rig.act(Intent::Down);
    assert!(rig.conversation().selected.is_none(), "down past the newest follows the end again");

    rig.act(Intent::Up);
    for _ in 0..5 {
        rig.act(Intent::PageUp);
    }
    assert_eq!(rig.messages().len(), 102, "coming near the start loaded the page before");
    for _ in 0..6 {
        rig.act(Intent::PageUp);
    }
    let view = rig.conversation();
    assert!(view.reached_start);
    assert_eq!(rig.messages().len(), 120);
    rig.act(Intent::Top);
    let view = rig.conversation();
    assert!(matches!(&view.rows[view.selected.unwrap()], Row::Message(m) if m.text.to_plain().ends_with("(1)")));
    rig.act(Intent::Bottom);
    assert!(rig.conversation().selected.is_none());
    rig.act(Intent::Back);
    assert_eq!(rig.ui.focus(), Focus::ChatList);
}

#[test]
fn up_in_an_empty_composer_goes_to_the_messages() {
    let mut rig = rig();
    rig.open(ids::BOB);
    assert_eq!(rig.ui.context(), Context::Composer);
    rig.act(Intent::Edit(TextEdit::Up));
    assert_eq!(rig.ui.focus(), Focus::Conversation);
    assert!(rig.conversation().selected.is_some());
    rig.act(Intent::Back);
    assert!(rig.conversation().selected.is_none());
    assert_eq!(rig.ui.focus(), Focus::Composer, "back from the messages is back to writing");
    rig.type_text("one\ntwo");
    rig.act(Intent::Edit(TextEdit::Up));
    assert_eq!(rig.ui.focus(), Focus::Composer, "with two lines, up moves inside the text first");
}

#[test]
fn sending_replying_and_editing_go_through_the_composer_modes() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.type_text("first line");
    rig.act(Intent::Edit(TextEdit::Newline));
    rig.type_text("second *line*");
    assert_eq!(rig.ui.composer().unwrap().action, "Send");
    rig.act(Intent::Activate);
    assert!(rig.ui.composer().unwrap().text.is_empty());
    let sent = rig.messages().pop().unwrap();
    assert_eq!(sent.text.to_plain(), "first line\nsecond line");
    assert!(sent.mine && sent.delivery != DeliveryMark::None);
    rig.until(|ui| ui.chat_list().rows[0].chat == ids::BOB);
    rig.until(|ui| ui.state().open.as_ref().unwrap().messages.last().unwrap().delivery == caute_domain::Delivery::Delivered);

    // Reply.
    let target = rig.select("Are you coming");
    rig.act(Intent::Message(MessageAction::Reply));
    let composer = rig.ui.composer().unwrap();
    let banner = composer.banner.unwrap();
    assert_eq!((banner.title.as_str(), banner.text.as_str()), ("Reply to Bob", "Are you coming on Friday?"));
    assert_eq!(rig.ui.focus(), Focus::Composer);
    rig.type_text("Yes!");
    rig.act(Intent::Activate);
    let reply = rig.messages().pop().unwrap();
    assert_eq!(reply.quote.unwrap().target, Some(target));
    assert!(rig.ui.composer().unwrap().banner.is_none());

    // Edit: the text comes back as it would be typed.
    rig.select("second line");
    rig.act(Intent::Message(MessageAction::Edit));
    let composer = rig.ui.composer().unwrap();
    assert_eq!((composer.text.as_str(), composer.action), ("first line\nsecond *line*", "Save"));
    rig.act(Intent::Edit(TextEdit::Insert(" (fixed)".into())));
    rig.act(Intent::Activate);
    let edited = rig.message("(fixed)");
    assert!(edited.edited && edited.text.to_plain() == "first line\nsecond line (fixed)");

    // Escape leaves a mode without sending.
    rig.select("Are you coming");
    rig.act(Intent::Message(MessageAction::Reply));
    rig.act(Intent::Back);
    assert!(rig.ui.composer().unwrap().banner.is_none());
    assert_eq!(rig.ui.focus(), Focus::Composer);

    // What the rules forbid is refused with words, not silently.
    rig.select("Are you coming");
    rig.act(Intent::Message(MessageAction::Edit));
    assert!(rig.notice().contains("not possible"));
    assert_eq!(rig.ui.composer().unwrap().action, "Send");
}

#[test]
fn reactions_toggle_through_the_menu() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.select("Are you coming");
    rig.act(Intent::Message(MessageAction::React));
    assert_eq!(rig.menu().items.len(), 8);
    rig.pick("🚀");
    assert_eq!(rig.message("Are you coming").reactions[0].emoji, "🚀");
    assert!(rig.message("Are you coming").reactions[0].mine);
    rig.act(Intent::Message(MessageAction::React));
    assert_eq!(rig.menu().items[6].hint, "remove");
    rig.pick("🚀");
    assert!(rig.message("Are you coming").reactions.is_empty());
}

#[test]
fn deleting_offers_only_the_allowed_ways() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.select("Are you coming");
    rig.act(Intent::ShowDeleteMenu);
    let question = rig.question();
    assert!(question.danger && !question.confirm_focused && question.title == "Delete message for me?", "one way: asked at once");
    rig.act(Intent::Activate);
    assert!(rig.messages().iter().any(|m| m.text.to_plain().contains("Are you coming")), "Enter alone deletes nothing");
    rig.act(Intent::ShowDeleteMenu);
    rig.confirm();
    assert!(rig.messages().iter().all(|m| !m.text.to_plain().contains("Are you coming")));
    assert!(rig.conversation().selected.is_none(), "the selection does not point at a deleted message");

    let own = rig.select("Lovely");
    rig.act(Intent::ShowDeleteMenu);
    assert_eq!(labels(&rig.menu()), ["Delete for me…", "Delete for everyone…"]);
    rig.pick("Delete for everyone");
    assert!(rig.question().text.contains("for everyone in the chat"));
    rig.confirm();
    let marked = rig.messages().into_iter().find(|m| m.id == own).unwrap();
    assert_eq!(marked.deleted.as_deref(), Some("deleted"));

    rig.open(ids::RUST);
    rig.select("cheap coins");
    rig.act(Intent::ShowMessageMenu);
    rig.pick("Moderate");
    rig.confirm();
    assert_eq!(rig.message("cheap coins").deleted.as_deref(), Some("moderated by alice"));
}

#[test]
fn several_messages_are_marked_and_forwarded_with_a_comment() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.select("Read this");
    rig.act(Intent::ToggleMark);
    rig.select("Are you coming");
    rig.act(Intent::ToggleMark);
    rig.select("Ignore my last");
    rig.act(Intent::ToggleMark);
    assert_eq!(rig.conversation().marked, 3);
    rig.act(Intent::ShowMessageMenu);
    assert_eq!(labels(&rig.menu()), ["Delete for me…", "Clear selection"], "a deleted message cannot be forwarded");
    rig.act(Intent::Back);
    rig.act(Intent::ToggleMark);
    assert_eq!(rig.conversation().marked, 2);
    rig.act(Intent::ShowMessageMenu);
    assert_eq!(rig.menu().title, "2 selected");
    assert_eq!(labels(&rig.menu()), ["Forward", "Copy text", "Delete for me…", "Clear selection"]);
    rig.pick("Forward");

    let sheet = rig.sheet();
    assert_eq!(sheet.title, "Forward 2 messages to…");
    assert_eq!(rig.ui.context(), Context::SheetSearch);
    let targets: Vec<_> = sheet.lines.iter().filter_map(|l| if let SheetLine::Action { label, .. } = l { Some(label.as_str()) } else { None }).collect();
    assert_eq!(targets, ["Rust friends", "Bob", "Private notes", "Carol"], "only chats the user can write to");
    rig.type_text("note");
    assert_eq!(rig.sheet().lines.len(), 1);
    rig.act(Intent::Activate);

    assert!(rig.ui.modals().is_empty());
    assert!(matches!(rig.ui.composer().unwrap().banner, Some(b) if b.title == "Forward 2 messages to Private notes"));
    assert_eq!((rig.ui.focus(), rig.ui.composer().unwrap().action), (Focus::Composer, "Forward"));
    assert_eq!(rig.conversation().marked, 0);
    rig.type_text("for later");
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.chat == ids::NOTES));
    let notes = rig.messages();
    let tail = &notes[notes.len() - 3..];
    assert!(tail[0].forwarded && tail[1].forwarded && !tail[2].forwarded);
    assert_eq!(tail[2].text.to_plain(), "for later");
    assert_eq!(rig.ui.composer().unwrap().action, "Send");
}

#[test]
fn a_file_is_received_opened_and_saved() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.select("Minutes of the meeting");
    rig.act(Intent::Message(MessageAction::OpenFile));
    assert!(rig.notice().contains("not possible"));
    rig.act(Intent::Message(MessageAction::ReceiveFile));
    rig.until(|ui| {
        let open = ui.state().open.as_ref().unwrap();
        open.messages.iter().any(|m| m.file.as_ref().is_some_and(|f| f.name == "minutes.pdf" && f.state == TransferState::Complete))
    });
    let file = rig.message("Minutes of the meeting").file.unwrap();
    assert_eq!(file.stage, FileStage::Complete);
    assert_eq!(file.actions, [MessageAction::OpenFile, MessageAction::SaveFile]);

    rig.act(Intent::Message(MessageAction::OpenFile));
    assert_eq!(rig.notice(), "Opened minutes.pdf");
    assert_eq!(rig.backend.opened(), ["minutes.pdf"]);

    // Saving opens the file browser in Downloads, on "save here".
    rig.act(Intent::Message(MessageAction::SaveFile));
    let browser = rig.browser();
    assert_eq!(browser.dir, std::path::PathBuf::from("/home/u/Downloads"));
    let rows: Vec<String> = browser.rows().into_iter().map(|row| row.label).collect();
    assert_eq!(rows, ["Save here as minutes.pdf", "..", "old.pdf"]);
    assert_eq!(rig.ui.context(), Context::Files);
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Saved to /home/u/Downloads/minutes.pdf");
    assert!(rig.ui.modals().is_empty());

    // An existing file is replaced only after a question.
    rig.act(Intent::Message(MessageAction::SaveFile));
    rig.act(Intent::Bottom);
    rig.act(Intent::Activate);
    assert!(rig.question().danger && rig.question().title == "Replace old.pdf?");
    rig.act(Intent::Back);
    assert_eq!(rig.ui.context(), Context::Files, "declined: back in the browser");

    // The typed path is the alternative: its suggestion is replaced by typing.
    rig.act(Intent::ShowPathForm);
    let form = rig.form();
    assert_eq!(form.fields[0].input.text(), "/home/u/Downloads/minutes.pdf");
    assert!(form.fields[0].input.all_selected());
    rig.type_text("/data/saved.pdf");
    assert_eq!(rig.form().fields[0].input.text(), "/data/saved.pdf");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Saved to /data/saved.pdf");
    assert!(rig.ui.modals().is_empty(), "the browser under the form is closed too");
    let saved: Vec<_> = rig.backend.exports().into_iter().map(|(_, path)| path.to_string_lossy().into_owned()).collect();
    assert_eq!(saved, ["/home/u/Downloads/minutes.pdf", "/data/saved.pdf"]);
    assert_eq!(rig.app.ports_for_tests().preferences.get("files.save_dir").as_deref(), Some("/data"), "the folder is remembered");
    rig.act(Intent::Message(MessageAction::SaveFile));
    assert_eq!(rig.browser().dir, std::path::PathBuf::from("/data"));
    // A typed folder keeps the file's name.
    rig.act(Intent::ShowPathForm);
    rig.type_text("/home/u");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Saved to /home/u/minutes.pdf");
}

#[test]
fn the_file_browser_walks_folders_filters_and_attaches() {
    let mut rig = rig();
    rig.open(ids::NOTES);
    rig.act(Intent::ShowAttach);
    let browser = rig.browser();
    assert_eq!((browser.purpose.clone(), browser.dir.clone()), (BrowsePurpose::Attach, "/home/u".into()));
    let labels = |rig: &Rig| rig.browser().rows().into_iter().map(|row| row.label).collect::<Vec<_>>();
    assert_eq!(labels(&rig), ["..", "Downloads/", "notes.txt"]);
    rig.act(Intent::ToggleHiddenFiles);
    assert_eq!(labels(&rig), ["..", ".config/", "Downloads/", "notes.txt"]);
    rig.act(Intent::ToggleHiddenFiles);
    // Typing narrows; Escape clears the filter before it closes the browser.
    rig.type_text("note");
    assert_eq!(labels(&rig), ["..", "notes.txt"]);
    assert_eq!(rig.browser().selected_kind(), Some(BrowseRowKind::File));
    rig.act(Intent::Back);
    assert_eq!(labels(&rig).len(), 3);
    // Backspace and Left with nothing typed go up; Right and Enter go in.
    rig.act(Intent::Edit(TextEdit::Backspace));
    assert_eq!(rig.browser().dir, std::path::PathBuf::from("/home"));
    rig.act(Intent::BrowseParent);
    assert_eq!(labels(&rig), ["data/", "home/", "pictures/"]);
    rig.act(Intent::Bottom);
    rig.act(Intent::Edit(TextEdit::Right));
    assert_eq!(labels(&rig), ["..", "cat.png", "dog.jpg"]);
    assert_eq!(rig.browser().rows()[2].detail, "1.4 MB");
    // A pasted folder is shown; a pasted file is attached.
    rig.act(Intent::Paste("/home/u/Downloads\n".into()));
    assert_eq!(rig.browser().dir, std::path::PathBuf::from("/home/u/Downloads"));
    rig.act(Intent::Paste("/pictures".into()));
    rig.act(Intent::Down);
    rig.act(Intent::Activate);
    assert!(rig.ui.modals().is_empty());
    assert_eq!(rig.ui.composer().unwrap().attachment.as_deref(), Some("dog.jpg (image)"));
    assert_eq!(rig.ui.focus(), Focus::Composer);
    rig.act(Intent::RemoveAttachment);
    // The folder is remembered for the next time.
    rig.act(Intent::ShowAttach);
    assert_eq!(rig.browser().dir, std::path::PathBuf::from("/pictures"));
    rig.act(Intent::Paste("/home/u/notes.txt".into()));
    assert_eq!(rig.ui.composer().unwrap().attachment.as_deref(), Some("notes.txt (file)"));
}

#[test]
fn an_attachment_and_a_timer_go_out_with_the_message() {
    let mut rig = rig();
    rig.open(ids::NOTES);
    rig.act(Intent::ShowAttach);
    rig.act(Intent::ShowPathForm);
    let form = rig.form();
    assert_eq!(form.fields[0].input.text(), "/home/u/");
    assert!(!form.fields[0].input.all_selected(), "the folder is a start to continue from");
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.act(Intent::Activate);
    assert!(rig.notice().contains("path") && matches!(rig.ui.modals().last(), Some(Modal::Form(_))), "an empty path keeps the form");
    rig.type_text("/pictures/missing.png");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "There is no such file.");
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.type_text("/pictures/cat.png");
    rig.act(Intent::Activate);
    assert!(rig.ui.modals().is_empty());
    assert_eq!(rig.ui.composer().unwrap().attachment.as_deref(), Some("cat.png (image)"));
    rig.act(Intent::ShowTimerMenu);
    rig.pick("5min");
    assert_eq!(rig.ui.composer().unwrap().timer.as_deref(), Some("5min"));
    rig.act(Intent::Activate);
    let sent = rig.messages().pop().unwrap();
    assert_eq!(sent.timed.as_deref(), Some("5min"));
    let file = sent.file.unwrap();
    assert_eq!((file.name.as_str(), file.media), ("cat.png", caute_presentation::conversation::Media::Image));
    assert!(rig.ui.composer().unwrap().attachment.is_none());
    rig.until(|ui| {
        ui.conversation().is_some_and(|c| {
            matches!(c.rows.last(), Some(Row::Message(m)) if m.file.as_ref().is_some_and(|f| f.stage == FileStage::Complete))
        })
    });
}

#[test]
fn drafts_stay_with_their_chat_and_show_in_the_list() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.type_text("half a thought");
    rig.open(ids::CAROL);
    assert!(rig.ui.composer().unwrap().text.is_empty());
    let list = rig.ui.chat_list();
    let bob = list.rows.iter().find(|r| r.chat == ids::BOB).unwrap();
    assert!(bob.draft && bob.preview == "half a thought");
    rig.open(ids::BOB);
    assert_eq!(rig.ui.composer().unwrap().text, "half a thought");
    assert!(!rig.ui.chat_list().rows.iter().any(|r| r.draft));
}

#[test]
fn mentions_complete_from_the_group_members() {
    let mut rig = rig();
    rig.open(ids::RUST);
    rig.until(|ui| {
        let mut probe = ui.composer().unwrap();
        probe.mention.take().is_none()
    });
    rig.type_text("thanks @");
    rig.until(|ui| ui.composer().unwrap().mention.is_some());
    let (names, selected) = rig.ui.composer().unwrap().mention.unwrap();
    assert_eq!((names, selected), (vec!["carol".to_owned(), "bob".into(), "erin".into(), "frank".into()], 0));
    rig.type_text("e");
    rig.act(Intent::FocusNext);
    assert_eq!(rig.ui.composer().unwrap().text, "thanks @erin ");
    assert_eq!(rig.ui.focus(), Focus::Composer, "tab completed instead of moving the focus");
    rig.act(Intent::Activate);
    assert_eq!(rig.backend.last_text(ids::RUST).as_deref(), Some("thanks @erin "));
}

#[test]
fn search_in_a_chat_finds_and_jumps_to_old_messages() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.act(Intent::StartChatSearch);
    assert_eq!(rig.ui.context(), Context::ChatSearch);
    rig.type_text("garden");
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.search.as_ref().is_some_and(|s| !s.status.is_empty())));
    let view = rig.conversation();
    let search = view.search.clone().unwrap();
    assert!(!search.editing);
    assert_eq!(search.status, "18 of 18");
    assert_eq!(rig.ui.context(), Context::Conversation);
    let Row::Message(found) = &view.rows[view.selected.unwrap()] else { panic!("a message is selected") };
    assert!(found.found && found.text.to_plain().contains("garden"));
    // Where in the text the words are, for a highlight.
    let plain = found.text.to_plain();
    assert!(!found.matches.is_empty());
    assert!(found.matches.iter().all(|&(start, end)| plain[start..end].eq_ignore_ascii_case("garden")));

    // Older hits are not loaded: stepping to them loads their surroundings.
    for _ in 0..17 {
        rig.act(Intent::SearchNext);
    }
    rig.until(|ui| ui.conversation().is_some_and(|c| c.selected.is_some()));
    let view = rig.conversation();
    assert_eq!(view.search.as_ref().unwrap().status, "1 of 18");
    let Row::Message(found) = &view.rows[view.selected.unwrap()] else { panic!("a message is selected") };
    assert_eq!(found.text.to_plain(), "How is the garden? (1)");

    // From there, moving down past what is loaded brings the newer pages back.
    for _ in 0..12 {
        rig.act(Intent::PageDown);
    }
    rig.act(Intent::Bottom);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.selected.is_none()));
    let newest = rig.messages().pop().unwrap();
    assert_eq!(newest.text.to_plain(), "Are you coming on Friday?");

    rig.act(Intent::StartChatSearch);
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.type_text("no such words");
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.search.as_ref().is_some_and(|s| s.status == "no matches")));
    rig.act(Intent::Back);
    assert!(rig.conversation().search.is_none());
}

#[test]
fn the_quoted_message_and_message_info_are_shown() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.select("Here it is.");
    rig.act(Intent::Message(MessageAction::ShowQuoted));
    let view = rig.conversation();
    let Row::Message(quoted) = &view.rows[view.selected.unwrap()] else { panic!("a message is selected") };
    assert!(quoted.text.to_plain().starts_with("Can you send me the report"));

    rig.select("section 3");
    rig.act(Intent::Message(MessageAction::Info));
    assert_eq!(rig.sheet().title, "Message info");
    assert!(rig.fact("Sent at").is_some());
    assert_eq!(rig.fact("From").as_deref(), Some("you"));
    assert_eq!(rig.fact("Marks").as_deref(), Some("edited"));
    assert!(rig.sheet().lines.contains(&SheetLine::Header("History (2 versions, newest first)".into())));
    rig.act(Intent::Back);

    rig.select("Read this");
    rig.act(Intent::Message(MessageAction::OpenLink));
    assert_eq!(rig.backend.opened(), ["https://simplex.chat/blog"]);
    rig.act(Intent::Message(MessageAction::Copy));
    assert_eq!(rig.backend.clipboard_text().as_deref(), Some("Read this: https://simplex.chat/blog"));
}

#[test]
fn incoming_messages_arrive_and_the_open_chat_stays_read() {
    let mut rig = rig();
    rig.open(ids::CAROL);
    let wakes = rig.wakes.load(Ordering::Relaxed);
    rig.backend.receive_text(ids::CAROL, "On my way").unwrap();
    rig.backend.receive_text(ids::RUST, "hello all").unwrap();
    rig.until(|ui| ui.chat_list().rows.iter().any(|r| r.chat == ids::RUST && r.unread == 3));
    assert!(rig.wakes.load(Ordering::Relaxed) > wakes, "the front end was woken");
    assert_eq!(rig.messages().pop().unwrap().text.to_plain(), "On my way");
    rig.until(|ui| ui.chat_list().rows.iter().any(|r| r.chat == ids::CAROL && r.unread == 0));
    assert_eq!(rig.backend.chat(ids::CAROL).unwrap().stats.unread, 0, "read in the core too");
}

// ---------------------------------------------------------------- people

#[test]
fn an_invitation_link_is_created_and_copied() {
    let mut rig = rig();
    rig.act(Intent::ShowNewChat);
    assert_eq!(rig.sheet().title, "New chat");
    rig.pick("Incognito");
    rig.pick("Create one-time invitation link");
    let link = rig.fact("Link").expect("the link is shown");
    assert!(link.contains("invitation"));
    rig.pick("Copy the link");
    assert_eq!(rig.backend.clipboard_text(), Some(link));
    let list = rig.ui.chat_list();
    let pending: Vec<_> = list.rows.iter().filter(|r| r.icon == ChatIcon::Connection).collect();
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().any(|r| r.preview == "you shared a one-time link (incognito)"));
}

#[test]
fn connecting_by_link_shows_the_plan_first() {
    let mut rig = rig();
    rig.act(Intent::ShowNewChat);
    rig.pick("Connect via a link");
    rig.act(Intent::Activate);
    assert!(rig.notice().contains("Paste"));
    rig.type_text("https://example.org/nothing");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "This is not a SimpleX link.");

    rig.pick("Connect via a link");
    rig.type_text(ids::CONTACT_LINK);
    rig.act(Intent::Activate);
    // The plan is a question, and the answer chooses the profile the contact sees.
    let plan = rig.menu();
    assert_eq!(plan.title, "Connect to the contact Zoe?");
    assert_eq!(labels(&plan), ["Connect with your profile", "Connect incognito"]);
    assert_eq!(plan.items[1].intent, Intent::Connect { link: ids::CONTACT_LINK.into(), incognito: true });
    assert!(rig.backend.chat(ids::BOB).is_some() && rig.ui.chat_list().rows.len() == 9, "nothing happened yet");
    rig.act(Intent::Activate);
    assert!(rig.ui.modals().is_empty());
    assert!(rig.notice().starts_with("Connecting"));
    rig.until(|ui| ui.chat_list().rows.iter().any(|r| r.title == "Zoe" && r.icon == ChatIcon::Contact));

    // A group link asks to join; a known link goes to the chat.
    rig.act(Intent::ShowNewChat);
    rig.pick("Connect via a link");
    rig.type_text(ids::GROUP_LINK);
    rig.act(Intent::Activate);
    assert_eq!(rig.menu().title, "Join the group Gardening?");
    assert_eq!(labels(&rig.menu()), ["Join with your profile", "Join incognito"]);
    rig.act(Intent::Back);
    rig.pick("Connect via a link");
    rig.type_text(ids::KNOWN_LINK);
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.chat == ids::BOB));
    assert!(rig.ui.modals().is_empty());
}

#[test]
fn the_address_is_created_set_to_auto_accept_and_deleted() {
    let mut rig = rig();
    rig.act(Intent::ShowNewChat);
    rig.pick("Your SimpleX address");
    assert_eq!(rig.sheet().title, "Your SimpleX address");
    rig.pick("Create address");
    assert!(rig.fact("Address").unwrap().contains("contact"));
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Toggle { on: false, .. })));
    rig.pick("Accept contact requests automatically");
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Toggle { on: true, .. })));
    rig.pick("Delete address");
    rig.confirm();
    assert!(rig.fact("Address").is_none());
    assert!(matches!(rig.sheet().kind, SheetKind::Address { address: Some(None) }));
}

#[test]
fn contact_details_alias_and_security_code() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.act(Intent::ShowChatInfo(None));
    assert_eq!(rig.sheet().title, "Bob");
    assert_eq!(rig.fact("Full name").as_deref(), Some("Robert Tables"));
    assert_eq!(rig.fact("Verified").as_deref(), Some("no"));
    let code = rig.sheet().lines.iter().find_map(|l| if let SheetLine::Text(t) = l { Some(t.clone()) } else { None }).unwrap();

    rig.pick("Alias");
    rig.type_text("Bobby");
    rig.act(Intent::Activate);
    assert_eq!(rig.sheet().title, "Bobby");
    assert_eq!(rig.conversation().title, "Bobby");

    rig.pick("Copy the code");
    assert_eq!(rig.backend.clipboard_text().as_deref(), Some(code.as_str()));
    rig.pick("Mark verified");
    rig.type_text("00000");
    rig.act(Intent::Activate);
    assert!(rig.notice().contains("does not match"));
    assert_eq!(rig.fact("Verified").as_deref(), Some("no"));
    rig.pick("Mark verified");
    rig.act(Intent::Paste(format!("{code}\n")));
    rig.act(Intent::Activate);
    assert_eq!(rig.fact("Verified").as_deref(), Some("yes"));
    rig.pick("Clear verification");
    assert_eq!(rig.fact("Verified").as_deref(), Some("no"));
}

// ---------------------------------------------------------------- groups

#[test]
fn group_details_and_member_roles_follow_the_users_role() {
    let mut rig = rig();
    rig.open(ids::RUST);
    rig.act(Intent::ShowChatInfo(None));
    let sheet = rig.sheet();
    assert_eq!(sheet.title, "Rust friends");
    assert_eq!(rig.fact("Your role").as_deref(), Some("admin"));
    assert!(sheet.lines.contains(&SheetLine::Header("Members (5)".into())));
    assert!(sheet.lines.contains(&SheetLine::Header("Past members".into())));
    assert_eq!(rig.fact("grace").as_deref(), Some("member · left"));
    assert!(!sheet.lines.iter().any(|l| matches!(l, SheetLine::Action { label, .. } if label.starts_with("Edit group"))), "owners only");

    // An admin cannot touch the owner...
    rig.pick("carol");
    assert_eq!(labels(&rig.menu()), ["Member info: write, block for me, verify…"], "nothing to manage, only to look at");
    rig.act(Intent::Back);
    // ...but manages a member, up to their own rank.
    rig.pick("bob");
    assert_eq!(labels(&rig.menu())[1..], ["Change role…", "Block for all", "Remove from group…"]);
    rig.pick("Change role");
    assert_eq!(labels(&rig.menu()), ["observer", "member", "moderator", "admin"]);
    assert_eq!(rig.menu().selected, 1);
    rig.pick("moderator");
    assert_eq!(rig.notice(), "bob is now moderator.");
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Person { name: label, hint, .. } if label == "bob" && hint == "moderator")));

    rig.pick("frank");
    rig.pick("Block for all");
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Person { name: label, hint, .. } if label == "frank" && hint.contains("blocked for all"))));
    rig.pick("frank");
    rig.pick("Remove from group");
    rig.confirm();
    assert!(rig.sheet().lines.contains(&SheetLine::Header("Members (4)".into())));
    assert_eq!(rig.fact("frank").as_deref(), Some("observer · removed · blocked for all"));

    // An intent the rules forbid is refused by the use case even if a view sent it anyway.
    let carol = caute_domain::MemberId(11);
    rig.act(Intent::MemberAction(GroupId(1), carol, Managing::SetRole(Role::Member)));
    assert!(rig.notice().contains("does not allow"));
}

#[test]
fn group_link_members_and_leaving() {
    let mut rig = rig();
    rig.act(Intent::AnswerRequest { chat: ids::REQUEST, accept: true, incognito: false });
    rig.until(|ui| ui.chat_list().rows.iter().any(|r| r.title == "Dave" && r.icon == ChatIcon::Contact));
    rig.act(Intent::ShowChatInfo(Some(ids::RUST)));
    // The link is created for a role, and deleted only after a question.
    rig.pick("Create a group link");
    assert_eq!(labels(&rig.menu()), ["New members join as member", "New members join as observer"]);
    rig.pick("New members join as observer");
    assert!(rig.fact("Link").unwrap().contains("group"));
    assert_eq!(rig.notice(), "Group link created: people join as observer.");
    rig.pick("Delete the group link");
    assert_eq!(rig.question().title, "Delete link?");
    rig.confirm();
    assert!(rig.fact("Link").is_none());

    rig.pick("Add a member");
    assert_eq!(rig.sheet().title, "Add a member");
    rig.type_text("car");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "This contact is already a member.");
    assert!(matches!(rig.sheet().kind, SheetKind::AddMember { .. }));
    rig.act(Intent::Edit(TextEdit::Clear));
    // The role of the new member is chosen first; an admin offers nothing above admin.
    rig.pick("Role of the new member");
    assert_eq!(labels(&rig.menu()), ["observer", "member", "moderator", "admin"]);
    assert_eq!(rig.menu().selected, 1);
    rig.pick("observer");
    assert!(matches!(rig.sheet().kind, SheetKind::AddMember { role: Role::Observer, .. }));
    // While a name is typed only the contacts are listed, so Enter invites the first match.
    rig.type_text("dav");
    assert!(matches!(&rig.sheet().lines[..], [SheetLine::Action { label, hint, .. }] if label == "Dave" && hint == "invite as observer"));
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Invitation sent: they will join as observer.");
    let sheet = rig.sheet();
    assert!(matches!(sheet.kind, SheetKind::GroupInfo { .. }), "back on the group's sheet");
    assert!(sheet.lines.iter().any(
        |l| matches!(l, SheetLine::Person { name, hint, .. } if name == "dave" && hint == "observer · invited")
    ));

    rig.pick("Leave group");
    assert_eq!(rig.question().text, "You will stop receiving messages from this group. Chat history will be preserved.");
    rig.confirm();
    assert_eq!(rig.fact("Your role").as_deref(), Some("not a member"));
    // A group the user left cannot be joined again without a new invitation.
    assert!(!rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, .. } if label == "Join group")));
    rig.until(|ui| ui.chat_list().rows.iter().any(|r| r.chat == ids::RUST && r.icon == ChatIcon::GroupInactive));

    // An observer sees the members but no way to manage them.
    rig.act(Intent::Back);
    rig.act(Intent::ShowChatInfo(Some(ids::NEWS)));
    assert!(!rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, .. } if label.starts_with("Add a member") || label.starts_with("Create a group link"))));
    rig.pick("editor");
    assert_eq!(labels(&rig.menu()).len(), 1, "an observer manages nobody");
}

#[test]
fn a_group_is_created_and_opened() {
    let mut rig = rig();
    rig.act(Intent::ShowNewChat);
    rig.pick("Create a group");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    assert!(rig.notice().contains("needs a name"));
    rig.type_text("Book club");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.title == "Book club"));
    assert!(rig.ui.modals().is_empty());
    assert_eq!(rig.conversation().subtitle, "1 member · you are owner");
    rig.act(Intent::ShowChatInfo(None));
    rig.pick("Edit group profile");
    assert_eq!(rig.form().fields.len(), 4);
    assert!(rig.form().fields[0].input.all_selected(), "the present name is a suggestion");
    rig.act(Intent::Edit(TextEdit::End));
    rig.act(Intent::Edit(TextEdit::Insert(" 2".into())));
    for _ in 0..4 {
        rig.act(Intent::Activate);
    }
    assert_eq!(rig.sheet().title, "Book club 2");
}

// ---------------------------------------------------------------- profiles

#[test]
fn profiles_are_listed_switched_created_and_hidden_ones_need_the_password() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.type_text("a draft that must not leak into another profile");
    rig.act(Intent::ShowProfiles);
    let sheet = rig.sheet();
    let names: Vec<_> = sheet.lines.iter().filter_map(|l| if let SheetLine::Person { name, hint, .. } = l { Some((name.as_str(), hint.as_str())) } else { None }).collect();
    assert_eq!(&names[..2], [("alice (Alice Liddell)", "active"), ("work (Alice at work)", "")], "the hidden profile is not listed");
    rig.pick("work");
    assert!(rig.ui.modals().is_empty());
    assert_eq!(rig.ui.status().profile, "work");
    assert!(rig.ui.conversation().is_none());
    assert_eq!(rig.ui.focus(), Focus::ChatList);
    let titles: Vec<_> = rig.ui.chat_list().rows.iter().map(|r| r.title.clone()).collect();
    assert_eq!(titles, ["Private notes", "Boss"]);
    assert!(!rig.ui.chat_list().rows.iter().any(|r| r.draft));

    rig.act(Intent::ShowProfiles);
    rig.pick("Open a hidden profile");
    assert!(rig.form().fields[0].secret);
    rig.type_text("guess");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "No hidden profile has this password.");
    assert_eq!(rig.ui.status().profile, "work");
    rig.pick("Open a hidden profile");
    rig.type_text(ids::HIDDEN_PASSWORD);
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.status().profile, "incognita");
    rig.act(Intent::ShowProfiles);
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Person { hint, .. } if hint == "active · hidden")));

    rig.pick("Create a profile");
    rig.type_text("travel");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.status().profile, "travel");
    assert!(rig.ui.modals().is_empty());
}

// ---------------------------------------------------------------- layers

#[test]
fn layers_close_in_order_and_errors_become_notices() {
    let mut rig = rig();
    rig.act(Intent::ShowMainMenu);
    assert_eq!(rig.ui.context(), Context::Menu);
    rig.act(Intent::Down);
    rig.act(Intent::Bottom);
    assert_eq!(rig.menu().selected, rig.menu().items.len() - 1);
    rig.act(Intent::Top);
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.context(), Context::Sheet, "the first item opens the new-chat sheet");
    rig.act(Intent::ShowHelp);
    assert_eq!(rig.ui.context(), Context::Help);
    rig.act(Intent::Back);
    rig.act(Intent::Back);
    assert_eq!(rig.ui.context(), Context::ChatList);

    rig.act(Intent::ShowSettings);
    assert_eq!(rig.fact("Chat core").as_deref(), Some("fake core 7.1.6"));
    rig.act(Intent::Back);

    rig.backend.fail_next(caute_application::AppError::Core("The server did not answer.".into()));
    rig.act(Intent::OpenChat(ids::CAROL));
    assert_eq!(rig.notice(), "The server did not answer.");
    rig.act(Intent::Down);
    assert_eq!(rig.notice(), "", "the next key clears the notice");

    assert!(!rig.ui.should_quit());
    rig.act(Intent::Quit);
    assert!(rig.ui.should_quit());
}

#[test]
fn sync_reports_changes_only_when_there_are_some() {
    let mut rig = rig();
    rig.until(|ui| ui.status().network == (3, 3));
    assert!(!rig.ui.sync(), "nothing happened since the last sync");
    rig.backend.receive_text(ids::CAROL, "ping").unwrap();
    rig.until(|ui| ui.chat_list().rows.iter().any(|r| r.chat == ids::CAROL && r.unread == 1));
    assert!(!rig.ui.sync());
}

#[test]
fn senders_are_domain_values_not_view_strings() {
    // The rows are built from domain messages; this guards the fixture the tests above rely on.
    let rig = rig();
    assert!(rig.backend.messages(ids::RUST).iter().any(|m| matches!(&m.sender, Sender::Member { role: Role::Owner, .. })));
}

// ---------------------------------------------------------------- input safety

#[test]
fn pasted_text_is_never_read_as_commands() {
    let mut rig = rig();
    // No chat is open and the list has the focus: the text goes nowhere.
    assert_eq!(rig.ui.context(), Context::ChatList);
    rig.act(Intent::Paste("spnq\nmi".into()));
    assert!(rig.ui.modals().is_empty() && !rig.ui.should_quit());
    assert!(rig.notice().contains("ignored"));

    // A conversation is open: the text lands in its composer, wherever the focus was.
    rig.open(ids::BOB);
    rig.act(Intent::Focus(Focus::ChatList));
    rig.act(Intent::Paste("two\r\nlines".into()));
    assert_eq!(rig.ui.focus(), Focus::Composer);
    assert_eq!(rig.ui.composer().unwrap().text, "two\nlines");
    rig.act(Intent::Edit(TextEdit::Up));
    rig.act(Intent::Edit(TextEdit::Up));
    assert_eq!(rig.ui.focus(), Focus::Conversation);
    rig.act(Intent::Paste(" more".into()));
    assert_eq!(rig.ui.composer().unwrap().text, "two more\nlines", "pasted at the cursor, which the arrows had moved");

    // A chat nobody can write in takes nothing.
    rig.open(ids::NEWS);
    rig.act(Intent::Paste("dd".into()));
    assert!(rig.ui.modals().is_empty() && rig.notice().contains("ignored"));

    // Menus and questions ignore it; one-line fields take it on one line.
    rig.act(Intent::ShowChatMenu(Some(ids::CAROL)));
    rig.act(Intent::Paste("3\ny\n".into()));
    assert_eq!(rig.menu().title, "Carol");
    rig.pick("Delete contact");
    rig.act(Intent::Paste("y\n".into()));
    assert!(!rig.question().confirm_focused && rig.backend.chat(ids::CAROL).is_some());
    rig.act(Intent::Back);
    rig.act(Intent::StartListSearch);
    rig.act(Intent::Paste("ca\nrol\n".into()));
    assert_eq!(rig.ui.chat_list().search.unwrap().0, "ca rol");
}

#[test]
fn quitting_by_a_plain_key_asks_first_and_stopping_a_transfer_too() {
    let mut rig = rig();
    // "query" and Enter typed into the chat list must not end the program.
    rig.act(Intent::ConfirmQuit);
    assert!(!rig.question().confirm_focused && !rig.question().danger);
    rig.act(Intent::Answer(true));
    rig.act(Intent::Activate);
    assert!(!rig.ui.should_quit() && rig.ui.modals().is_empty());
    rig.act(Intent::ConfirmQuit);
    rig.act(Intent::FocusNext);
    rig.act(Intent::Activate);
    assert!(rig.ui.should_quit());

    let mut rig = self::rig();
    rig.open(ids::BOB);
    rig.select("Minutes of the meeting");
    rig.act(Intent::Message(MessageAction::ReceiveFile));
    rig.act(Intent::Message(MessageAction::CancelFile));
    assert_eq!(rig.question().title, "Stop receiving file?");
    rig.act(Intent::Activate);
    assert_ne!(rig.message("Minutes of the meeting").file.unwrap().stage, FileStage::Cancelled, "Enter is Cancel");
    rig.act(Intent::Message(MessageAction::CancelFile));
    rig.confirm();
    assert_eq!(rig.message("Minutes of the meeting").file.unwrap().stage, FileStage::Cancelled);
}

// ---------------------------------------------------------------- lists, marks, tags

#[test]
fn the_list_is_narrowed_to_a_kind_of_chat_and_rows_are_marked() {
    let mut rig = rig();
    let chips: Vec<String> = rig.ui.chat_list().chips.into_iter().map(|chip| chip.label).collect();
    assert_eq!(&chips[..5], ["Unread", "Favourites", "Contacts", "Groups", "Notes"], "no business chats: no such filter");
    rig.act(Intent::SetChatFilter(Some(ChatFilter::Groups)));
    let groups = rig.ui.chat_list();
    assert!(groups.rows.len() == 3 && groups.rows.iter().all(|row| matches!(row.chat, ChatRef::Group(_))));
    assert!(groups.chips.iter().any(|chip| chip.label == "Groups" && chip.active && chip.intent == Intent::SetChatFilter(None)));
    // One key walks through the kinds, then the tags, then everything.
    rig.act(Intent::CycleFilter);
    assert!(rig.ui.chat_list().rows.iter().all(|row| row.chat == ids::NOTES));
    rig.act(Intent::CycleFilter);
    let tagged = rig.ui.chat_list();
    assert!(tagged.chips.iter().any(|chip| chip.active && chip.label.contains("Friends")) && !tagged.rows.is_empty());
    for _ in 0..rig.ui.state().tags.len() {
        rig.act(Intent::CycleFilter);
    }
    assert_eq!(rig.ui.chat_list().rows.len(), 9, "everything again");
    rig.act(Intent::CycleFilter);
    let contacts = rig.ui.chat_list();
    assert!(contacts.rows.iter().any(|row| row.chat == ids::REQUEST) && contacts.rows.iter().any(|row| row.chat == ids::PENDING));
    assert!(contacts.rows.iter().all(|row| !matches!(row.chat, ChatRef::Group(_) | ChatRef::Notes(_))));
    rig.act(Intent::Back);
    assert_eq!(rig.ui.chat_list().rows.len(), 9);

    let list = rig.ui.chat_list();
    let mark = |chat| list.rows.iter().find(|row| row.chat == chat).unwrap().mark;
    assert_eq!(mark(ids::REQUEST), RowMark::NeedsAnswer);
    assert_eq!(mark(ids::PENDING), RowMark::Pending);
    assert_eq!(mark(ids::MALLORY), RowMark::Pending);
    assert_eq!(mark(ids::BOB), RowMark::Normal);
}

#[test]
fn tags_are_managed_from_the_list() {
    let mut rig = rig();
    rig.act(Intent::ShowTagList);
    assert_eq!(rig.sheet().title, "Tags (chat lists)");
    rig.pick("New tag");
    rig.type_text("Travel");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, hint, .. } if label == "Travel" && hint.starts_with("0 chats"))));
    rig.pick("Travel");
    assert!(rig.ui.chat_list().rows.is_empty(), "the list shows the chats of the tag");
    rig.pick("Show all chats");
    assert_eq!(rig.ui.chat_list().rows.len(), 9);
    rig.pick("Delete \"Travel\"");
    assert_eq!(rig.question().text, "No chat has this tag.");
    rig.confirm();
    assert!(rig.ui.state().tags.iter().all(|tag| tag.text != "Travel"));
}

// ---------------------------------------------------------------- unread, secrets, links, reports

#[test]
fn a_chat_with_unread_messages_opens_at_the_first_of_them() {
    let mut rig = rig();
    rig.open(ids::RUST);
    let view = rig.conversation();
    let at = view.first_unread.expect("the unread line is there");
    assert_eq!(view.rows[at], Row::Unread(UnreadRule::new(2)));
    let Row::Message(first) = &view.rows[at + 1] else { panic!("a message follows the line") };
    assert!(first.text.to_plain().contains("can you review my patch"));
    assert!(first.sender.is_some(), "the name is shown again after the line");
    assert!(view.selected.is_none(), "nothing is selected: the view decides how to show the line");
    // Answering takes the line away; so does coming back later.
    rig.type_text("on it");
    rig.act(Intent::Activate);
    assert!(rig.conversation().first_unread.is_none());
    // Shown, so read: the next opening has no line.
    rig.show_all();
    rig.open(ids::BOB);
    rig.open(ids::RUST);
    assert!(rig.conversation().first_unread.is_none());
    // A message that arrives while the chat is elsewhere gets the line next time.
    rig.open(ids::NOTES);
    rig.backend.receive_text(ids::CAROL, "Are you there?").unwrap();
    rig.until(|ui| ui.chat_list().rows.iter().any(|row| row.chat == ids::CAROL && row.unread == 1));
    rig.open(ids::CAROL);
    let view = rig.conversation();
    assert_eq!(view.rows[view.first_unread.unwrap()], Row::Unread(UnreadRule::new(1)));
}

// review app-8 (conversation.rs:955)
#[test]
fn a_blocked_members_message_is_hidden_until_it_is_revealed() {
    let mut rig = rig();
    rig.open(ids::RUST);
    let sent = rig.backend.receive_file(ids::RUST, "insult.pdf", 10).unwrap();
    rig.until(|ui| ui.conversation().is_some_and(|c| c.rows.iter().any(|row| matches!(row, Row::Message(m) if m.id == sent.id))));
    // As the core marks what a blocked member sends.
    let blocked = caute_domain::Message {
        text: caute_domain::FormattedText::plain("an insult"),
        quote: Some(caute_domain::Quote { message: None, author: "dan".into(), text: "a quoted insult".into() }),
        reactions: vec![caute_domain::ReactionCount { reaction: caute_domain::Reaction("👎".into()), count: 1, mine: false }],
        deletion: Some(caute_domain::Deletion::Blocked),
        ..sent
    };
    rig.app.store().dispatch(&caute_application::events::DomainEvent::MessageChanged { chat: ids::RUST, message: blocked.clone() });
    rig.ui.wait_idle();
    let row = |rig: &Rig| rig.messages().into_iter().find(|m| m.id == blocked.id).unwrap();
    let hidden = row(&rig);
    assert_eq!(hidden.deleted.as_deref(), Some("blocked"));
    assert!(hidden.text.to_plain().is_empty() && hidden.file.is_none() && hidden.quote.is_none() && hidden.reactions.is_empty());

    rig.act(Intent::SelectMessage(blocked.id));
    rig.act(Intent::Message(MessageAction::Reveal));
    let shown = row(&rig);
    assert_eq!((shown.deleted.as_deref(), shown.text.to_plain().as_str()), (Some("blocked"), "an insult"));
    assert!(shown.file.is_some() && shown.quote.is_some());
    rig.act(Intent::Message(MessageAction::Reveal));
    assert!(row(&rig).text.to_plain().is_empty());
}

#[test]
fn secret_text_is_revealed_and_several_links_are_offered() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.select("The door code");
    let row = rig.message("The door code");
    assert!(row.actions.contains(&MessageAction::Reveal) && !row.revealed);
    rig.act(Intent::Message(MessageAction::Reveal));
    assert!(rig.message("The door code").revealed);
    rig.act(Intent::Message(MessageAction::Reveal));
    assert!(!rig.message("The door code").revealed);
    assert!(!rig.message("Are you coming").actions.contains(&MessageAction::Reveal));

    rig.act(Intent::Focus(Focus::Composer));
    rig.type_text("see https://a.example/one and https://b.example/two");
    rig.act(Intent::Activate);
    rig.select("see https://a.example");
    rig.act(Intent::Message(MessageAction::OpenLink));
    assert_eq!(labels(&rig.menu()), ["https://a.example/one", "https://b.example/two"]);
    rig.pick("https://b.example");
    assert_eq!(rig.backend.opened(), ["https://b.example/two"]);
}

#[test]
fn a_members_message_is_reported_to_the_moderators() {
    let mut rig = rig();
    // An admin moderates and has nothing to report to.
    rig.open(ids::RUST);
    assert!(!rig.message("cheap coins").actions.contains(&MessageAction::Report));
    // An observer cannot moderate, but can tell the moderators.
    rig.open(ids::NEWS);
    rig.select("Version 7.1");
    assert!(rig.message("Version 7.1").actions.contains(&MessageAction::Report));
    rig.act(Intent::Message(MessageAction::Report));
    assert_eq!(
        labels(&rig.menu()),
        ["Spam", "Inappropriate content", "Community guidelines violation", "Inappropriate profile", "Another reason"]
    );
    rig.pick("Spam");
    assert_eq!(rig.form().title, "Report: spam");
    rig.type_text("not really");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Report sent to moderators.");
    assert!(rig.ui.modals().is_empty());
}

// ---------------------------------------------------------------- invitations

#[test]
fn an_invitation_to_a_group_is_answered_from_the_list_and_the_conversation() {
    let mut rig = rig();
    let mut invited = rig.backend.chat(ids::OLD).unwrap();
    invited.kind = caute_domain::ChatKind::Group { my_role: Role::Member, member: false, invited: true, members: 3 };
    rig.backend.push(caute_application::events::DomainEvent::ChatChanged(invited));
    rig.until(|ui| ui.chat_list().rows.iter().any(|row| row.icon == ChatIcon::GroupInvited));
    let row = rig.ui.chat_list().rows.into_iter().find(|row| row.chat == ids::OLD).unwrap();
    assert_eq!((row.mark, row.preview.as_str()), (RowMark::NeedsAnswer, "you are invited to the group · open to join"));

    // Opening it asks at once.
    rig.act(Intent::OpenChat(ids::OLD));
    assert_eq!(rig.menu().title, "You are invited to the group Old project");
    assert_eq!(labels(&rig.menu()), ["Join", "Delete invitation…"]);
    rig.act(Intent::Back);
    // Declined for now: the conversation says what it waits for, and Enter asks again.
    let view = rig.conversation();
    assert_eq!(view.subtitle, "you are invited to this group");
    assert_eq!(view.prompt, Some(("Join this group".into(), Intent::ShowJoinGroup(GroupId(3)))));
    assert_eq!(rig.ui.composer().unwrap().disabled.as_deref(), Some("You are invited to this group. Join it to write here."));
    assert_eq!(rig.ui.focus(), Focus::Conversation);
    rig.act(Intent::Activate);
    assert_eq!(labels(&rig.menu()), ["Join", "Delete invitation…"]);
    rig.act(Intent::Back);
    rig.act(Intent::ShowChatMenu(Some(ids::OLD)));
    assert_eq!(labels(&rig.menu())[0], "Join group");
    rig.pick("Join group");
    assert_eq!(rig.notice(), "You joined the group.");
    rig.until(|ui| ui.conversation().is_some_and(|view| view.prompt.is_none() && view.icon == ChatIcon::Group));
}

// ---------------------------------------------------------------- one profile

#[test]
fn a_profile_is_renamed_muted_hidden_and_deleted() {
    let mut rig = rig();
    rig.act(Intent::ShowProfiles);
    rig.act(Intent::ShowProfileMenu(ids::WORK));
    assert_eq!(labels(&rig.menu()), ["Switch to this profile", "Rename…", "Mute", "Hide…", "Delete…"]);
    rig.pick("Rename");
    assert!(rig.form().fields[0].input.all_selected());
    rig.type_text("office");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "The profile is now called office.");
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, .. } if label.starts_with("office"))));

    rig.act(Intent::SetProfileMuted(ids::WORK, true));
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Person { hint, .. } if hint == "muted")));
    rig.act(Intent::ShowProfileMenu(ids::WORK));
    rig.pick("Unmute");
    assert!(rig.ui.state().profiles.iter().all(|p| p.notifications));

    // Hiding asks for the password twice; the profile leaves the list.
    rig.act(Intent::ShowHideProfile(ids::WORK));
    rig.type_text("secret");
    rig.act(Intent::Activate);
    rig.type_text("secrex");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "The two passwords differ.");
    rig.act(Intent::Down);
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.type_text("secret");
    rig.act(Intent::Activate);
    assert!(rig.notice().starts_with("The profile is hidden"));
    assert!(!rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, .. } if label.starts_with("office"))));
    // Opened with its password, it can be shown again.
    rig.pick("Open a hidden profile");
    rig.type_text("secret");
    rig.act(Intent::Activate);
    rig.until(|ui| ui.status().profile == "office");
    rig.act(Intent::ShowProfileMenu(ids::WORK));
    assert_eq!(labels(&rig.menu()), ["Rename…", "Mute", "Unhide…", "Delete…"]);
    rig.pick("Unhide");
    rig.type_text("secret");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "The profile is shown in the list again.");
    assert!(rig.ui.state().profiles.iter().any(|p| p.id == ids::WORK && !p.hidden));

    // Deleting the active profile switches away first, after the question
    // and the choice of the classic app.
    rig.act(Intent::ConfirmDeleteProfile(ids::WORK));
    let question = rig.question();
    assert!(question.danger && question.title == "Delete chat profile office?");
    assert_eq!(question.text, "All chats and messages will be deleted - this cannot be undone!");
    rig.confirm();
    assert_eq!(rig.menu().title, "Delete chat profile for");
    assert_eq!(labels(&rig.menu()), ["Profile and server connections", "Local profile data only"]);
    rig.pick("Profile and server connections");
    rig.until(|ui| ui.status().profile == "alice");
    assert_eq!(rig.notice(), "The profile office was deleted.");
    assert!(rig.ui.state().profiles.iter().all(|p| p.id != ids::WORK));
    assert_eq!(rig.backend.deleted_profiles(), [(ids::WORK, true)]);
}

// ---------------------------------------------------------------- prepared chats

#[test]
fn a_chat_made_from_a_link_says_it_is_not_connected_and_offers_to_connect() {
    let mut rig = rig();
    // What the built-in "Ask SimpleX Team" contact is: known, shown, not connected.
    let team = rig.app.ports_for_tests().prepared.prepare(ids::ALICE, "https://smp.example/a#key%2Fteam").unwrap();
    rig.until(|ui| ui.chat_list().rows.iter().any(|row| row.chat == team));
    let row = rig.ui.chat_list().rows.into_iter().find(|row| row.chat == team).unwrap();
    assert_eq!((row.preview.as_str(), row.mark), ("open to connect", RowMark::NeedsAnswer), "not \"connecting…\" forever");

    rig.act(Intent::OpenChat(team));
    let view = rig.conversation();
    assert_eq!(view.subtitle, "not connected yet");
    assert_eq!(view.prompt, Some(("Connect".into(), Intent::ShowConnectPrepared(team))));
    assert_eq!(rig.ui.composer().unwrap().disabled.as_deref(), Some("You are not connected yet. Connect to write here."));
    assert_eq!(rig.ui.focus(), Focus::Conversation);
    rig.act(Intent::Activate);
    assert_eq!(rig.menu().title, "Connect to Team?");
    assert_eq!(labels(&rig.menu()), ["Connect with your profile", "Connect incognito", "Delete this chat…"]);
    rig.pick("Connect with your profile");
    rig.until(|ui| ui.conversation().is_some_and(|view| view.prompt.is_none()));
    assert!(rig.ui.composer().unwrap().disabled.is_none());
    assert_eq!(rig.ui.chat_list().rows.into_iter().find(|row| row.chat == team).unwrap().mark, RowMark::Normal);
}

// ---------------------------------------------------------------- chat details and settings screens

#[test]
fn a_new_database_gets_a_passphrase_typed_twice() {
    let mut rig = rig_with(FakeBackend::new());
    let stage = |rig: &Rig| match rig.ui.screen() {
        Screen::Unlock(view) => view.stage,
        other => panic!("not the unlock screen: {other:?}"),
    };
    rig.type_text("pass word");
    rig.act(Intent::Activate);
    assert!(matches!(stage(&rig), UnlockStage::NewDatabase { repeat: false, problem: Some(problem) } if problem.contains("without spaces")));
    rig.type_text("s3cret");
    rig.act(Intent::Activate);
    assert_eq!(stage(&rig), UnlockStage::NewDatabase { repeat: true, problem: None });
    rig.type_text("s3cres");
    rig.act(Intent::Activate);
    assert!(matches!(stage(&rig), UnlockStage::NewDatabase { repeat: false, problem: Some(problem) } if problem.contains("differ")));
    rig.type_text("s3cret");
    rig.act(Intent::Activate);
    rig.act(Intent::Back);
    assert_eq!(stage(&rig), UnlockStage::NewDatabase { repeat: false, problem: None }, "Escape starts over");
    rig.type_text("s3cret");
    rig.act(Intent::Activate);
    rig.type_text("s3cret");
    rig.act(Intent::Activate);
    assert!(matches!(rig.ui.screen(), Screen::FirstProfile(_)));
    assert!(rig.backend.is_open());
}

fn toggle(sheet: &Sheet, label: &str) -> bool {
    sheet
        .lines
        .iter()
        .find_map(|line| match line {
            SheetLine::Toggle { label: l, on, .. } if l.starts_with(label) => Some(*on),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no toggle \"{label}\" in {:?}", sheet.lines))
}

fn hint(sheet: &Sheet, label: &str) -> String {
    sheet
        .lines
        .iter()
        .find_map(|line| match line {
            SheetLine::Action { label: l, hint, .. } if l.starts_with(label) => Some(hint.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no action \"{label}\" in {:?}", sheet.lines))
}

#[test]
fn contact_preferences_timer_and_lifetime_are_changed() {
    let mut rig = rig();
    rig.act(Intent::ShowChatInfo(Some(ids::BOB)));
    rig.pick("Preferences");
    assert_eq!(rig.sheet().title, "Preferences: Bob");
    rig.pick("Voice messages");
    assert_eq!(labels(&rig.menu())[0], "As your profile says");
    rig.pick("No");
    assert!(hint(&rig.sheet(), "Voice messages").starts_with("you: no"));
    // The timer of the chat.
    rig.pick("Messages disappear after");
    rig.pick("1h");
    assert_eq!(hint(&rig.sheet(), "Messages disappear after"), "1h");
    // How long messages stay on this device: shortening asks first.
    rig.pick("Keep messages");
    rig.pick("Delete after 1w");
    assert!(rig.question().danger && rig.question().title == "Delete messages older than 1w?");
    rig.confirm();
    assert_eq!(hint(&rig.sheet(), "Keep messages"), "deleted after 1w");
    rig.pick("Keep messages");
    rig.pick("Keep for ever");
    assert_eq!(hint(&rig.sheet(), "Keep messages"), "kept for ever");
}

#[test]
fn group_preferences_are_for_owners_and_members_are_dealt_with_personally() {
    let mut rig = rig();
    // An admin sees what the group allows but cannot change it.
    rig.act(Intent::ShowChatPreferences(Some(ids::RUST)));
    assert!(rig.sheet().lines.iter().all(|line| !matches!(line, SheetLine::Toggle { .. })));
    rig.act(Intent::SetGroupFeature(GroupId(1), caute_domain::GroupFeature::Voice, false));
    assert!(rig.notice().contains("Only owners"));
    rig.act(Intent::Back);

    // One member: info, block for me, the manage menu behind it.
    rig.act(Intent::ShowChatInfo(Some(ids::RUST)));
    rig.pick("bob");
    assert_eq!(labels(&rig.menu())[0], "Member info: write, block for me, verify…");
    rig.pick("Member info");
    assert_eq!(rig.sheet().title, "bob");
    assert_eq!(rig.fact("Role").as_deref(), Some("member"));
    rig.pick("Block for me");
    assert!(rig.notice().contains("hidden for you"));
    assert_eq!(rig.fact("Blocked").as_deref(), Some("blocked by you"));
    rig.pick("Unblock for me");
    assert!(rig.fact("Blocked").is_none());
    rig.pick("Role, block for all, remove");
    assert!(labels(&rig.menu()).contains(&"Change role…"));
}

#[test]
fn an_owner_changes_group_features_the_link_role_and_sees_who_reacted() {
    let mut rig = rig();
    rig.act(Intent::ShowNewChat);
    rig.pick("Create a group");
    rig.type_text("Owners");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.title == "Owners"));
    let Some(ChatRef::Group(group)) = rig.ui.conversation().map(|c| c.chat) else { panic!("a group is open") };
    rig.act(Intent::ShowChatPreferences(None));
    let before = toggle(&rig.sheet(), "Voice messages");
    rig.pick("Voice messages");
    assert_eq!(toggle(&rig.sheet(), "Voice messages"), !before);
    rig.pick("Messages disappear after");
    rig.pick("5min");
    assert_eq!(hint(&rig.sheet(), "Messages disappear after"), "5min");
    rig.act(Intent::Back);

    rig.act(Intent::CreateGroupLinkAs(group, Role::Member));
    rig.act(Intent::ShowGroupLink(group));
    assert_eq!(hint(&rig.sheet(), "People who join are"), "member");
    rig.pick("People who join are");
    rig.pick("New members join as observer");
    assert_eq!(hint(&rig.sheet(), "People who join are"), "observer");
    rig.act(Intent::Back);

    rig.open(ids::RUST);
    let id = rig.select("review my patch");
    rig.act(Intent::ReactWith { message: id, emoji: "👍".into() });
    assert!(rig.message("review my patch").actions.contains(&MessageAction::WhoReacted));
    rig.act(Intent::Message(MessageAction::WhoReacted));
    let sheet = rig.sheet();
    assert_eq!(sheet.title, "Reactions");
    assert!(sheet.lines.iter().any(|line| matches!(line, SheetLine::Header(h) if h.starts_with("👍"))), "{:?}", sheet.lines);
}

#[test]
fn tags_are_renamed_and_reordered() {
    let mut rig = rig();
    let names = |rig: &Rig| rig.ui.state().tags.iter().map(|tag| tag.text.clone()).collect::<Vec<_>>();
    assert_eq!(names(&rig), ["Friends", "Work"]);
    rig.act(Intent::ShowTagList);
    rig.pick("    move \"Work\" up");
    assert_eq!(names(&rig), ["Work", "Friends"]);
    rig.pick("Rename \"Work\"");
    rig.type_text("Office");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    assert_eq!(names(&rig), ["Office", "Friends"]);
    assert!(rig.ui.chat_list().chips.iter().any(|chip| chip.label.contains("Office")));
}

#[test]
fn a_link_with_a_preview_becomes_a_chat_that_waits_for_connect() {
    let mut rig = rig();
    rig.act(Intent::ShowNewChat);
    rig.pick("Connect via a link");
    rig.type_text("https://simplex.chat/a#key%2Fhelpdesk");
    rig.act(Intent::Activate);
    let sheet = rig.sheet();
    assert!(matches!(sheet.kind, SheetKind::LinkPreview { .. }), "{:?}", rig.ui.modals());
    assert_eq!(sheet.title, "Connect: Helpdesk");
    assert_eq!(rig.fact("Their greeting").as_deref(), Some("Hello! Write me what you need."));
    rig.until(|ui| ui.conversation().is_some());
    assert_eq!(rig.conversation().subtitle, "not connected yet", "the chat is there, nothing was sent");
    rig.pick("First message");
    rig.type_text("Hi, I have a question");
    rig.act(Intent::Activate);
    assert_eq!(hint(&rig.sheet(), "First message"), "Hi, I have a question");
    rig.pick("Connect with your profile");
    rig.until(|ui| ui.modals().is_empty() && ui.conversation().is_some_and(|view| view.prompt.is_none()));
    assert!(rig.messages().iter().any(|m| m.text.to_plain() == "Hi, I have a question"));
}

#[test]
fn the_settings_change_network_privacy_and_the_own_profile() {
    let mut rig = rig();
    rig.act(Intent::ShowSettings);
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, .. } if label == "Network…")));
    rig.pick("Network");
    assert_eq!(rig.sheet().title, "Network");
    rig.pick("SOCKS proxy");
    rig.type_text("not a proxy");
    rig.act(Intent::Activate);
    assert!(rig.notice().contains("host:port"));
    rig.pick("SOCKS proxy");
    rig.type_text("127.0.0.1:9050");
    rig.act(Intent::Activate);
    assert_eq!(hint(&rig.sheet(), "SOCKS proxy"), "127.0.0.1:9050");
    rig.pick("Use private routing");
    rig.pick("always");
    assert_eq!(hint(&rig.sheet(), "Use private routing"), "always");
    rig.pick("Timeouts");
    assert_eq!(rig.form().fields.len(), 6);
    rig.type_text("0");
    for _ in 0..6 {
        rig.act(Intent::Activate);
    }
    assert!(rig.notice().contains("shorter than a second"), "{}", rig.notice());
    rig.act(Intent::Back);

    rig.pick("Privacy");
    let before = toggle(&rig.sheet(), "Send receipts to contacts");
    rig.pick("Send receipts to contacts");
    assert_eq!(toggle(&rig.sheet(), "Send receipts to contacts"), !before);
    rig.act(Intent::Back);

    rig.pick("Your profile…");
    assert_eq!(rig.fact("Name").as_deref(), Some("alice"));
    rig.pick("Change name and description");
    rig.type_text("alicia");
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    rig.type_text("gardener");
    rig.act(Intent::Activate);
    assert_eq!(rig.fact("About you").as_deref(), Some("gardener"));
    rig.until(|ui| ui.status().profile == "alicia");
}

#[test]
fn servers_and_operators_are_listed_and_changed() {
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Servers)));
    let sheet = rig.sheet();
    assert!(sheet.lines.iter().any(|l| matches!(l, SheetLine::Header(h) if h == "Operators")));
    assert!(sheet.lines.iter().any(|l| matches!(l, SheetLine::Action { hint, .. } if hint.starts_with("preset"))));
    rig.pick("Add a message server");
    rig.type_text("smp://abc@smp.example.org");
    rig.act(Intent::Activate);
    assert!(rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, hint, .. } if label == "smp.example.org" && hint.starts_with("yours"))), "{}", rig.notice());
    rig.pick("smp.example.org");
    assert_eq!(labels(&rig.menu()), ["Do not use for new connections", "Test the server", "Copy the address", "Delete…"]);
    rig.pick("Delete");
    rig.confirm();
    assert!(!rig.sheet().lines.iter().any(|l| matches!(l, SheetLine::Action { label, .. } if label == "smp.example.org")));
    rig.pick("Read the conditions of use");
    assert_eq!(rig.sheet().title, "Conditions of use");
}

#[test]
fn the_chat_is_stopped_and_started_and_the_console_talks_to_the_core() {
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Console)));
    assert_eq!((rig.ui.context(), rig.sheet().input_label()), (Context::SheetSearch, "Command"));
    rig.type_text("/version");
    rig.act(Intent::Activate);
    let SheetKind::Console { output, .. } = rig.sheet().kind else { panic!("the console") };
    assert_eq!(output.first().map(String::as_str), Some("> /version"));
    assert!(output.len() > 1);
    rig.act(Intent::Back);

    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Database)));
    assert_eq!(rig.fact("Chat").as_deref(), Some("running"));
    assert!(rig.fact("Files and media").is_some());
    rig.pick("Stop chat");
    assert!(!rig.question().confirm_focused);
    rig.confirm();
    assert_eq!(rig.ui.screen(), Screen::Stopped);
    assert_eq!(rig.ui.context(), Context::Stopped);
    rig.act(Intent::StartChat);
    assert_eq!(rig.ui.screen(), Screen::Main);
}

#[test]
fn the_passphrase_is_changed_and_the_data_exported_and_imported() {
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Database)));
    rig.pick("Change or remove the passphrase");
    rig.act(Intent::Activate);
    rig.type_text("new-pass");
    rig.act(Intent::Activate);
    rig.type_text("new-pas");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "The two new passphrases differ.");
    rig.act(Intent::Down);
    rig.act(Intent::Down);
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.type_text("new-pass");
    rig.act(Intent::Activate);
    assert!(rig.notice().starts_with("The passphrase was changed"), "{}", rig.notice());
    assert_eq!(rig.ui.screen(), Screen::Main, "the chat runs again");

    rig.pick("Export everything");
    assert!(rig.form().fields[0].input.text().starts_with("~/simplex-chat-2026-12-21"));
    rig.type_text("/data/export.zip");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Exported to /data/export.zip");

    rig.pick("Import an archive");
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.type_text("/data/missing.zip");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "There is no such file.");
}

#[test]
fn a_pointer_acts_on_a_message_mention_and_link_in_one_intent() {
    let mut rig = rig();
    rig.open(ids::BOB);
    let offer = rig.message("Minutes of the meeting").id;
    rig.act(Intent::MessageActionOn { message: offer, action: MessageAction::ReceiveFile });
    rig.until(|ui| {
        ui.state().open.as_ref().unwrap().messages.iter().any(|m| m.file.as_ref().is_some_and(|f| f.name == "minutes.pdf" && f.state == TransferState::Complete))
    });
    let picture = rig.message("tomatoes").picture.expect("a photo has a picture");
    assert!(!picture.video && picture.file.is_some(), "the photo's file is here");

    rig.open(ids::RUST);
    rig.until(|ui| {
        let mut probe = ui.composer().unwrap();
        probe.mention.take().is_none()
    });
    rig.type_text("hi @");
    rig.until(|ui| ui.composer().unwrap().mention.is_some());
    rig.act(Intent::PickMention(2));
    assert_eq!(rig.ui.composer().unwrap().text, "hi @erin ");

    rig.act(Intent::ConnectVia(ids::KNOWN_LINK.to_owned()));
    rig.until(|ui| ui.conversation().is_some_and(|c| c.chat == ids::BOB));
}

#[test]
fn stages_and_marks_have_words() {
    assert_eq!(FileStage::Running { percent: 42 }.words(), "42%");
    assert_eq!(FileStage::Complete.words(), "");
    assert_eq!(DeliveryMark::Delivered.words(), "delivered");
    assert_eq!(DeliveryMark::Failed("no route".into()).words(), "not sent: no route");
    assert_eq!(caute_presentation::conversation::find_matches("Garden, GARDEN, gard", "garden"), [(0, 6), (8, 14)]);
    assert!(caute_presentation::conversation::find_matches("x", " ").is_empty());
}

// ---------------------------------------------------------------- links, notification preview, reading

#[test]
fn a_link_whose_text_names_another_place_is_asked_about_first() {
    let mut rig = rig();
    rig.act(Intent::OpenLink { target: "https://evil.example/x".into(), shown: Some("bank.example".into()) });
    let question = rig.question();
    assert!(question.text.contains("bank.example") && question.text.contains("https://evil.example/x"), "{question:?}");
    assert!(rig.backend.opened().is_empty(), "nothing opened before the user agrees");
    rig.confirm();
    assert_eq!(rig.backend.opened(), ["https://evil.example/x"]);
    // Text that is the address itself opens at once.
    rig.act(Intent::OpenLink { target: "https://ok.example".into(), shown: Some("ok.example".into()) });
    assert!(rig.ui.modals().is_empty());
    assert_eq!(rig.backend.opened().len(), 2);
}

/// review: a long link text pushed the real address out of the question.
#[test]
fn a_question_about_a_link_names_the_address_before_anything_the_sender_wrote() {
    let mut rig = rig();
    let shown = format!("https://bank.example\n\nleads to:\nhttps://bank.example{}", "\nmore words".repeat(1000));
    rig.act(Intent::OpenLink { target: "https://evil.example/x".into(), shown: Some(shown) });
    let text = rig.question().text;
    let address = text.find("https://evil.example/x").expect("the address");
    assert!(address < text.find("bank.example").expect("the link's text"), "{text}");
    assert!(text.chars().count() < 200, "short enough for any window: {text}");
    assert_eq!(text.lines().count(), 3, "the sender's text adds no lines: {text}");
}

#[test]
fn the_notification_preview_is_chosen_on_the_privacy_page() {
    use caute_application::notifications::NotificationPreview;
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Privacy)));
    let shown = |rig: &Rig| {
        rig.sheet().lines.into_iter().find_map(|line| match line {
            SheetLine::Action { label, hint, .. } if label == "Show preview" => Some(hint),
            _ => None,
        })
    };
    assert_eq!(shown(&rig).as_deref(), Some(NotificationPreview::DEFAULT.title()));
    rig.pick("Show preview");
    assert_eq!(labels(&rig.menu()), ["Message text", "Contact name", "Hidden"]);
    rig.pick("Contact name");
    assert_eq!(shown(&rig).as_deref(), Some("Contact name"));
    assert_eq!(rig.app.change_privacy().notification_preview(), NotificationPreview::Contact);
}

#[test]
fn a_chat_marked_unread_on_screen_stays_unread_until_another_is_opened() {
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.show_all();
    let bob = |rig: &Rig| rig.ui.chat_list().rows.iter().find(|r| r.chat == ids::BOB).cloned().unwrap();
    assert!(!bob(&rig).attention);
    rig.act(Intent::ShowChatMenu(Some(ids::BOB)));
    rig.pick("Mark unread");
    rig.show_all();
    assert!(bob(&rig).attention, "what is still on screen does not undo the mark");
    rig.open(ids::CAROL);
    rig.open(ids::BOB);
    rig.show_all();
    assert!(!bob(&rig).attention, "opened again and shown, it is read");
}

#[test]
fn a_pasted_picture_becomes_the_attachment() {
    let mut rig = rig();
    rig.open(ids::BOB);
    let png = b"\x89PNG\r\n\x1a\n0000".to_vec();
    rig.act(Intent::PasteImage(png.clone()));
    let attached = rig.ui.composer().and_then(|composer| composer.attachment).expect("an attachment");
    assert!(attached.contains("pasted.png"), "{attached}");
    rig.act(Intent::PasteImage(b"GIF89a".to_vec()));
    assert_eq!(rig.notice(), "Only PNG and JPEG pictures can be pasted.");
}

// ---------------------------------------------------------------- front-end settings: closing, density

#[test]
fn closing_the_window_asks_once_and_the_settings_offer_three_choices() {
    use caute_presentation::appearance::PREF_UI_STYLE;
    use caute_presentation::{close_decision, CloseBehavior as C, CloseDecision as D, UiStyle, PREF_CLOSE_TO_TRAY};
    // The rule: without a tray the window never hides.
    for behavior in [C::Ask, C::Tray, C::Quit] {
        assert_eq!(close_decision(false, behavior), D::Quit);
    }
    assert_eq!(close_decision(true, C::Ask), D::Ask);
    assert_eq!(close_decision(true, C::Tray), D::Hide);
    assert_eq!(close_decision(true, C::Quit), D::Quit);
    // Values stored by earlier versions keep their meaning.
    assert_eq!(C::from_preference(Some("true")), C::Tray);
    assert_eq!(C::from_preference(Some("false")), C::Quit);
    assert_eq!(C::from_preference(Some("tray")), C::Tray);
    assert_eq!(C::from_preference(None), C::Ask);

    // A terminal: neither row.
    let mut rig = rig();
    rig.ui.set_front_end("tui", false);
    rig.act(Intent::ShowSettings);
    let labels = |rig: &Rig| rig.sheet().lines.iter().filter_map(|l| match l {
        SheetLine::Action { label, .. } => Some(label.clone()),
        _ => None,
    }).collect::<Vec<_>>();
    assert!(!labels(&rig).iter().any(|l| l.starts_with("When the window") || l.starts_with("Interface style")));
    rig.act(Intent::Back);

    // A window with a tray: "ask" until answered.
    rig.ui.set_front_end("window", true);
    rig.ui.offer_appearance(false);
    assert_eq!(rig.ui.close_behavior(), C::Ask);
    rig.act(Intent::ShowSettings);
    assert_eq!(hint(&rig.sheet(), "When the window is closed"), "ask");
    assert_eq!(hint(&rig.sheet(), "Interface style"), "normal");
    assert_eq!(hint(&rig.sheet(), "Keys"), "standard");
    rig.pick("When the window is closed");
    rig.pick("Keep running");
    assert_eq!(hint(&rig.sheet(), "When the window is closed"), "keep running in the tray");
    rig.pick("Interface style");
    rig.pick("Minimal");
    assert_eq!(rig.ui.appearance().style, UiStyle::Minimal);
    assert_eq!(hint(&rig.sheet(), "Interface style"), "minimal");
    rig.pick("When the window is closed");
    rig.pick("Ask");
    rig.act(Intent::Back);

    // The close button: a question; "remember" is on and can be turned off.
    rig.act(Intent::Settings(SettingsIntent::AskOnClose { remember: true }));
    rig.pick("☑ Remember");
    rig.pick("Keep running");
    assert_eq!(rig.ui.take_close_answer(), Some(C::Tray));
    assert_eq!(rig.ui.close_behavior(), C::Ask, "not remembered");
    assert!(!rig.ui.should_quit());
    rig.act(Intent::Settings(SettingsIntent::AskOnClose { remember: true }));
    rig.pick("Keep running");
    assert_eq!(rig.ui.take_close_answer(), Some(C::Tray));
    assert_eq!(rig.ui.close_behavior(), C::Tray, "remembered");
    rig.until(|ui| ui.preference(PREF_CLOSE_TO_TRAY).as_deref() == Some("tray"));
    rig.until(|ui| ui.preference(PREF_UI_STYLE).as_deref() == Some("minimal"));
    // Quit: the program ends.
    rig.act(Intent::Settings(SettingsIntent::AnswerClose { keep: false, remember: true }));
    assert_eq!(rig.ui.close_behavior(), C::Quit);
    assert!(rig.ui.should_quit());
}

// ---------------------------------------------------------------- slash commands, key mode, chat numbers

#[test]
fn slash_commands_run_complete_and_never_get_sent() {
    use caute_presentation::{KeyMode, UiStyle};
    let mut rig = rig();
    rig.ui.offer_appearance(false);
    rig.open(ids::BOB);
    let sent = rig.messages().len();
    // The hint line lists what matches; Tab completes.
    rig.type_text("/mu");
    let hint = rig.ui.composer().unwrap().commands.expect("a command hint");
    assert_eq!(hint.names, ["/mute"]);
    rig.act(Intent::FocusNext);
    assert_eq!(rig.ui.composer().unwrap().text, "/mute");
    rig.act(Intent::Activate);
    assert!(rig.ui.composer().unwrap().text.is_empty());
    rig.until(|ui| ui.chat_list().rows.iter().any(|row| row.chat == ids::BOB && row.muted));
    assert_eq!(rig.ui.context(), Context::Composer, "writing goes on");
    rig.type_text("/unmute");
    rig.act(Intent::Activate);
    rig.until(|ui| ui.chat_list().rows.iter().any(|row| row.chat == ids::BOB && !row.muted));
    // Unknown: a notice, the text stays, nothing is sent.
    rig.type_text("/frobnicate");
    rig.act(Intent::Activate);
    assert!(rig.notice().contains("/frobnicate"), "{}", rig.notice());
    assert_eq!(rig.ui.composer().unwrap().text, "/frobnicate");
    assert_eq!(rig.messages().len(), sent);
    // `//` sends a message that starts with a slash.
    rig.act(Intent::Edit(TextEdit::Clear));
    rig.type_text("//etc is a folder");
    rig.act(Intent::Activate);
    rig.until(|ui| ui.conversation().is_some_and(|c| c.rows.iter().any(|r| matches!(r, Row::Message(m) if m.text.to_plain() == "/etc is a folder"))));
    // Appearance commands change the settings at once.
    rig.type_text("/style minimal");
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.appearance().style, UiStyle::Minimal);
    rig.type_text("/keys vim");
    rig.act(Intent::Activate);
    assert_eq!(rig.ui.appearance().keys, KeyMode::Vim);
    rig.type_text("/theme dark");
    rig.act(Intent::Activate);
    assert!(rig.ui.appearance().dark);
    // A command that opens a layer leaves the field to it.
    rig.type_text("/info");
    rig.act(Intent::Activate);
    assert!(matches!(rig.ui.modals().last(), Some(Modal::Sheet(_))));
    rig.act(Intent::Back);
    // /quote replies to the newest message.
    rig.type_text("/quote");
    rig.act(Intent::Activate);
    assert!(rig.ui.composer().unwrap().banner.is_some_and(|banner| banner.title.starts_with("Reply to")));
}

#[test]
fn chats_have_numbers_and_can_be_switched_by_them() {
    let mut rig = rig();
    let list = rig.ui.chat_list();
    assert!(list.rows.iter().enumerate().all(|(index, row)| row.number == index + 1));
    assert!(list.rows.iter().all(|row| matches!(row.prefix, '#' | '@' | '*')));
    let (first, second) = (list.rows[0].chat, list.rows[1].chat);
    rig.act(Intent::GoToChat(caute_presentation::intent::ChatJump::Number(2)));
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(second));
    rig.act(Intent::GoToChat(caute_presentation::intent::ChatJump::Previous));
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(first));
    rig.act(Intent::GoToChat(caute_presentation::intent::ChatJump::Next));
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(second));
    rig.act(Intent::GoToChat(caute_presentation::intent::ChatJump::Number(99)));
    assert!(rig.notice().contains("99"));
}

#[test]
fn vim_keys_follow_the_focus_and_the_status_line_says_so() {
    use caute_presentation::keymode::{Key, KeyPress};
    use caute_presentation::KeyMode;
    let mut rig = rig();
    rig.ui.offer_appearance(false);
    let press = |rig: &mut Rig, key: KeyPress| {
        let used = rig.ui.press(key);
        rig.ui.wait_idle();
        used
    };
    // Standard mode: the presenter takes no key.
    assert!(!press(&mut rig, KeyPress::char('j')));
    assert_eq!(rig.ui.status_line().mode, None);
    rig.act(Intent::Appearance(AppearanceIntent::SetKeyMode(KeyMode::Vim)));
    assert_eq!(rig.ui.status_line().mode, Some("NORMAL"));
    // 2 then Enter opens the second chat; the composer has the keys: INSERT.
    let second = rig.ui.chat_list().rows[1].chat;
    assert!(press(&mut rig, KeyPress::char('2')));
    assert_eq!(rig.ui.status_line().pending, "2");
    assert!(press(&mut rig, KeyPress::key(Key::Enter)));
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(second));
    assert_eq!(rig.ui.status_line().mode, Some("INSERT"));
    assert!(!press(&mut rig, KeyPress::char('j')), "typing in INSERT is the field's");
    // Esc: NORMAL in the conversation; k selects a message, r replies to it.
    assert!(press(&mut rig, KeyPress::key(Key::Escape)));
    assert_eq!(rig.ui.status_line().mode, Some("NORMAL"));
    assert_eq!(rig.ui.context(), Context::Conversation);
    press(&mut rig, KeyPress::char('k'));
    assert!(rig.conversation().selected.is_some());
    let words: Vec<&str> = rig.ui.status_line().hints.iter().map(|hint| hint.words).collect();
    assert!(words.contains(&"reply"));
    press(&mut rig, KeyPress::char('r'));
    assert_eq!(rig.ui.context(), Context::Composer);
    assert!(rig.ui.composer().unwrap().banner.is_some());
    // Esc in a reply cancels the reply first (the standard map's Back).
    assert!(!press(&mut rig, KeyPress::key(Key::Escape)));
    rig.act(Intent::Back);
    assert!(press(&mut rig, KeyPress::key(Key::Escape)));
    // gT: the previous chat; `:` writes a command.
    let first = rig.ui.chat_list().rows[0].chat;
    press(&mut rig, KeyPress::char('g'));
    press(&mut rig, KeyPress::char('T'));
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(first));
    assert!(press(&mut rig, KeyPress::key(Key::Escape)), "back to NORMAL");
    press(&mut rig, KeyPress::char(':'));
    assert_eq!(rig.ui.composer().unwrap().text, "/");
    assert!(rig.ui.composer().unwrap().commands.is_some());
}

#[test]
fn a_day_rule_says_how_long_the_chat_was_quiet() {
    let mut rig = rig();
    rig.open(ids::BOB);
    // The seeded chat spans days; rules after a long silence name it.
    let rules: Vec<_> = rig.conversation().rows.into_iter().filter_map(|row| match row { Row::Day(rule) => Some(rule), _ => None }).collect();
    assert!(!rules.is_empty());
    assert!(rules[0].idle.is_none(), "nothing before the first");
    assert!(rules.iter().all(|rule| rule.short.len() >= 10), "{rules:?}");
    // Bob's two days are a few hours apart: too short to be worth saying
    // (`format::idle_label` is tested with the gaps that are).
    assert!(rules.iter().all(|rule| rule.idle.is_none()), "{rules:?}");
}
