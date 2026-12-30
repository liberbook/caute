//! Settings, the database, dialogs and late answers, driven as a front end
//! would against the in-memory backend.

use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use caute_application::ports::{ChatLifetime, NetworkSettings, PrivateRouting};
use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::ChatRef;
use caute_presentation::files::{FolderEntry, Folders};
use caute_presentation::modal::{Confirm, Sheet, SheetLine};
use caute_presentation::{
    ClockInfo, Focus, Intent, MessageAction, Modal, Presenter, Screen, SettingsIntent, SettingsPage, TextEdit, UnlockStage,
};

struct Rig {
    backend: FakeBackend,
    app: Arc<App>,
    ui: Presenter,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

/// A made-up file system: nothing touches the disk.
struct Tree;

impl Folders for Tree {
    fn list(&self, dir: &std::path::Path) -> Result<Vec<FolderEntry>, String> {
        let file = |name: &str| FolderEntry { name: name.to_owned(), is_dir: false, size: 10 };
        match dir.to_str() {
            Some("/home/u") => Ok(vec![FolderEntry { name: "Downloads".into(), is_dir: true, size: 0 }, file("backup.zip")]),
            Some("/home/u/Downloads") => Ok(vec![file("old.pdf")]),
            _ => Err("no such folder".to_owned()),
        }
    }

    fn home(&self) -> std::path::PathBuf {
        "/home/u".into()
    }

    fn is_dir(&self, path: &std::path::Path) -> bool {
        self.list(path).is_ok()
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
    let clock = ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None };
    let mut ui = Presenter::new(Arc::clone(&app), clock, || {}).with_folders(Arc::new(Tree));
    ui.start();
    ui.wait_idle();
    Rig { backend, app, ui }
}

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

    /// What the user does while the worker is busy: nothing is waited for.
    fn at_once(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.sync();
    }

    fn insert(text: &str) -> Intent {
        Intent::Edit(TextEdit::Insert(text.into()))
    }

    fn type_text(&mut self, text: &str) {
        self.act(Self::insert(text));
    }

    fn open(&mut self, chat: ChatRef) {
        self.act(Intent::OpenChat(chat));
        self.ui.wait_idle();
        assert_eq!(self.ui.conversation().map(|c| c.chat), Some(chat));
    }

    /// Keeps the worker thread busy until the sender is dropped.
    fn busy(&self) -> Sender<()> {
        let (release, wait) = channel::<()>();
        self.app.run(move |_| {
            let _ = wait.recv();
            Ok(())
        });
        release
    }

    fn index(&self, label: &str) -> usize {
        let found = match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.items.iter().position(|item| item.label.starts_with(label)),
            Some(Modal::Sheet(sheet)) => sheet.lines.iter().position(|line| match line {
                SheetLine::Action { label: l, .. } | SheetLine::Toggle { label: l, .. } => l.starts_with(label),
                _ => false,
            }),
            _ => None,
        };
        found.unwrap_or_else(|| panic!("no item \"{label}\" in {:?}", self.ui.modals().last()))
    }

    fn pick(&mut self, label: &str) {
        let index = self.index(label);
        self.act(Intent::Pick(index));
    }

    fn pick_at_once(&mut self, label: &str) {
        let index = self.index(label);
        self.at_once(Intent::Pick(index));
    }

    fn sheet(&self) -> Sheet {
        match self.ui.modals().last() {
            Some(Modal::Sheet(sheet)) => sheet.clone(),
            other => panic!("expected a sheet, found {other:?}"),
        }
    }

    fn question(&self) -> Confirm {
        match self.ui.modals().last() {
            Some(Modal::Confirm(confirm)) => confirm.clone(),
            other => panic!("expected a question, found {other:?}"),
        }
    }

    fn notice(&self) -> String {
        self.ui.status().notice.unwrap_or_default()
    }

    fn network(&self) -> NetworkSettings {
        self.app.ports_for_tests().network.settings().unwrap()
    }

    fn stage(&self) -> UnlockStage {
        match self.ui.screen() {
            Screen::Unlock(view) => view.stage,
            other => panic!("not the unlock screen: {other:?}"),
        }
    }
}

// ---------------------------------------------------------------- files

// review layers.rs:148
#[test]
fn agreeing_to_replace_a_file_saves_it() {
    let mut rig = rig();
    rig.open(ids::BOB);
    let garden = rig
        .ui
        .state()
        .open
        .as_ref()
        .and_then(|open| open.messages.iter().find(|m| m.file.as_ref().is_some_and(|f| f.is_available())))
        .map(|m| m.id)
        .expect("a message with its file on this device");
    rig.act(Intent::MessageActionOn { message: garden, action: MessageAction::SaveFile });
    rig.act(Intent::Bottom);
    rig.act(Intent::Activate);
    assert_eq!(rig.question().title, "Replace old.pdf?");
    rig.act(Intent::Pick(0));
    assert_eq!(rig.notice(), "Saved to /home/u/Downloads/old.pdf");
    assert_eq!(rig.backend.exports().len(), 1);
    assert!(rig.ui.modals().is_empty(), "the browser is closed");
}

// ---------------------------------------------------------------- message lifetime

// review F5
#[test]
fn following_the_profiles_lifetime_asks_first_because_it_can_delete() {
    let mut rig = rig();
    rig.act(Intent::ShowChatPreferences(Some(ids::BOB)));
    rig.pick("Keep messages");
    rig.pick("Keep for ever");
    let lifetime = |rig: &Rig| rig.app.queries().chat_lifetime(ids::BOB).unwrap();
    assert_eq!(lifetime(&rig), ChatLifetime::Never);
    rig.pick("Keep messages");
    // The menu opens on this entry: a second Enter must not delete anything.
    rig.act(Intent::Activate);
    assert_eq!(lifetime(&rig), ChatLifetime::Never, "nothing is changed before the answer");
    let question = rig.question();
    assert!(question.danger && !question.confirm_focused);
    rig.act(Intent::Activate);
    assert_eq!(lifetime(&rig), ChatLifetime::Never, "Enter is \"Cancel\"");
    rig.pick("Keep messages");
    rig.pick("As the profile says");
    rig.act(Intent::Pick(0));
    assert_eq!(lifetime(&rig), ChatLifetime::FollowProfile);
}

// ---------------------------------------------------------------- settings changed quickly

// review settings.rs:627
#[test]
fn a_second_quick_network_change_keeps_the_first() {
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Network)));
    let busy = rig.busy();
    rig.pick_at_once("SOCKS proxy");
    rig.at_once(Rig::insert("127.0.0.1:9050"));
    rig.at_once(Intent::Activate);
    rig.pick_at_once("Use private routing");
    rig.pick_at_once("never");
    drop(busy);
    rig.ui.wait_idle();
    let network = rig.network();
    assert_eq!(network.private_routing, PrivateRouting::Never);
    assert_eq!(network.socks_proxy.as_deref(), Some("127.0.0.1:9050"), "the proxy was not undone");
}

// review settings.rs:627, the same mistake with the servers
#[test]
fn quick_changes_of_servers_and_operators_all_count() {
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Servers)));
    let operators = |rig: &Rig| rig.app.queries().operators().unwrap().iter().map(|o| o.enabled).collect::<Vec<_>>();
    assert_eq!(operators(&rig), [true, false]);
    let busy = rig.busy();
    rig.at_once(Intent::Settings(SettingsIntent::SetServerEnabled(0, false)));
    rig.pick_at_once("Add a message server");
    rig.at_once(Rig::insert("smp://abc@smp.example.org"));
    rig.at_once(Intent::Activate);
    rig.at_once(Intent::Settings(SettingsIntent::SetOperatorEnabled(1, false)));
    rig.at_once(Intent::Settings(SettingsIntent::SetOperatorEnabled(2, true)));
    drop(busy);
    rig.ui.wait_idle();
    let servers = rig.app.queries().servers().unwrap();
    assert!(!servers[0].enabled, "the first change was not undone");
    assert!(servers.iter().any(|s| s.address == "smp://abc@smp.example.org"), "{}", rig.notice());
    assert_eq!(operators(&rig), [false, true]);
}

// review settings.rs:627, the same mistake with the own profile
#[test]
fn quick_changes_of_the_own_profile_all_count() {
    let mut rig = rig();
    let own = |rig: &Rig| rig.app.queries().own_profile().unwrap();
    let with_picture = caute_application::ports::OwnProfile { image: Some("data:image/png;base64,AA==".into()), ..own(&rig) };
    rig.app.update_own_profile().execute(&with_picture).unwrap();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::OwnProfile)));
    let busy = rig.busy();
    rig.at_once(Intent::Settings(SettingsIntent::RemovePicture));
    rig.pick_at_once("Change name and description");
    rig.at_once(Rig::insert("alicia"));
    for _ in 0..3 {
        rig.at_once(Intent::Activate);
    }
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!((own(&rig).display_name.as_str(), own(&rig).image), ("alicia", None));
}

// ---------------------------------------------------------------- export

// review F14
#[test]
fn exporting_over_an_existing_file_asks_first() {
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Database)));
    rig.pick("Export everything");
    rig.type_text("~/backup.zip");
    rig.act(Intent::Activate);
    assert!(rig.backend.archives().0.is_empty(), "nothing is replaced before the answer");
    let question = rig.question();
    assert!(question.danger && question.title == "Replace backup.zip?");
    rig.act(Intent::Activate);
    assert!(rig.backend.archives().0.is_empty(), "Enter is \"Cancel\"");
    rig.pick("Export everything");
    rig.type_text("~/backup.zip");
    rig.act(Intent::Activate);
    rig.act(Intent::Pick(0));
    assert_eq!(rig.notice(), "Exported to /home/u/backup.zip");
    assert_eq!(rig.backend.archives().0.len(), 1);
}

// review F14
#[test]
fn two_exports_of_one_day_are_suggested_different_names() {
    let mut rig = rig();
    let name = |rig: &mut Rig, now: i64| {
        rig.ui.set_clock(ClockInfo { today: "2026-12-21".into(), zone: 60.into(), now: Some(now) });
        rig.act(Intent::Settings(SettingsIntent::ShowExportForm));
        let Some(Modal::Form(form)) = rig.ui.modals().last().cloned() else { panic!("the form") };
        rig.act(Intent::Back);
        form.fields[0].input.text().to_owned()
    };
    assert_eq!(name(&mut rig, 14 * 60 + 5), "~/simplex-chat-2026-12-21-1505.zip");
    assert_eq!(name(&mut rig, 16 * 60), "~/simplex-chat-2026-12-21-1700.zip");
}

// ---------------------------------------------------------------- a new database

// review F15
#[test]
fn an_empty_field_after_a_refused_passphrase_does_not_mean_no_encryption() {
    for refused in [&["s3cret", "s3cres"][..], &["pass word"][..], &["pass word", "pass word"][..]] {
        let mut rig = rig_with(FakeBackend::new());
        for typed in refused {
            rig.type_text(typed);
            rig.act(Intent::Activate);
        }
        // Enter pressed once more, or held down.
        for _ in 0..3 {
            rig.act(Intent::Activate);
            assert!(!rig.backend.is_open(), "{refused:?}: a database was made without encryption");
        }
        assert!(matches!(rig.stage(), UnlockStage::NewDatabase { repeat: false, problem: Some(_) }));
        // The passphrase can still be chosen...
        rig.type_text("s3cret");
        rig.act(Intent::Activate);
        rig.type_text("s3cret");
        rig.act(Intent::Activate);
        assert!(rig.backend.is_open());
        assert_eq!(rig.backend.passphrase(), "s3cret");
    }
}

// review F15
#[test]
fn going_on_without_encryption_stays_possible() {
    let mut rig = rig_with(FakeBackend::new());
    rig.act(Intent::Activate);
    assert!(rig.backend.is_open(), "nothing was typed: the empty field is the choice");

    let mut rig = rig_with(FakeBackend::new());
    rig.type_text("pass word");
    rig.act(Intent::Activate);
    rig.act(Intent::Back);
    assert_eq!(rig.stage(), UnlockStage::NewDatabase { repeat: false, problem: None }, "Escape starts over");
    rig.act(Intent::Activate);
    assert!(rig.backend.is_open());
}

// ---------------------------------------------------------------- late answers

fn draft(rig: &Rig) -> String {
    rig.ui.composer().map(|composer| composer.text).unwrap_or_default()
}

// review F7
#[test]
fn the_question_about_a_link_does_not_open_over_what_is_being_written() {
    let mut rig = rig();
    rig.open(ids::BOB);
    let busy = rig.busy();
    rig.at_once(Intent::ConnectVia(ids::GROUP_LINK.into()));
    rig.at_once(Rig::insert("hello"));
    drop(busy);
    rig.ui.wait_idle();
    assert!(rig.ui.modals().is_empty(), "{:?}", rig.ui.modals());
    assert!(rig.notice().contains("Gardening"), "a notice says so: {}", rig.notice());
    rig.at_once(Rig::insert(" bob"));
    assert_eq!(draft(&rig), "hello bob");
}

// review F7
#[test]
fn a_link_of_a_known_contact_does_not_switch_the_chat_under_the_text() {
    let mut rig = rig();
    rig.open(ids::RUST);
    let busy = rig.busy();
    rig.at_once(Intent::ConnectVia(ids::KNOWN_LINK.into()));
    rig.at_once(Rig::insert("hello"));
    drop(busy);
    rig.ui.wait_idle();
    rig.ui.wait_idle();
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(ids::RUST));
    assert!(rig.notice().contains("Bob"), "a notice says so: {}", rig.notice());
}

// review F7
#[test]
fn a_chat_made_from_a_link_waits_in_the_list_when_the_user_went_on() {
    let mut rig = rig();
    rig.open(ids::BOB);
    let busy = rig.busy();
    rig.at_once(Intent::ConnectVia("https://simplex.chat/a#key%2Fhelpdesk".into()));
    rig.at_once(Intent::ShowSettings);
    drop(busy);
    rig.ui.wait_idle();
    rig.ui.wait_idle();
    assert_eq!(rig.sheet().title, "Settings");
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(ids::BOB));
    assert!(rig.notice().contains("Helpdesk"), "a notice says so: {}", rig.notice());
    assert!(rig.ui.chat_list().rows.iter().any(|row| row.title == "Helpdesk"));
}

// review F7
#[test]
fn a_pasted_picture_is_not_attached_in_another_chat() {
    let mut rig = rig();
    rig.open(ids::BOB);
    // Typing on in the same chat keeps the picture.
    let busy = rig.busy();
    rig.at_once(Intent::PasteImage(b"\x89PNG\r\n\x1a\nxx".to_vec()));
    rig.at_once(Rig::insert("look"));
    drop(busy);
    rig.ui.wait_idle();
    assert!(rig.ui.composer().unwrap().attachment.is_some());
    rig.act(Intent::RemoveAttachment);

    let busy = rig.busy();
    rig.at_once(Intent::PasteImage(b"\x89PNG\r\n\x1a\nxx".to_vec()));
    rig.at_once(Intent::OpenChat(ids::RUST));
    drop(busy);
    rig.ui.wait_idle();
    rig.ui.wait_idle();
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(ids::RUST));
    assert!(rig.ui.composer().unwrap().attachment.is_none(), "it was pasted for another chat");
    assert!(rig.notice().contains("not attached"), "{}", rig.notice());
}

// review F7
#[test]
fn a_connection_that_was_made_does_not_switch_away_from_what_is_being_written() {
    let mut rig = rig();
    rig.act(Intent::ConnectVia("https://simplex.chat/a#key%2Fhelpdesk".into()));
    rig.ui.wait_idle();
    let busy = rig.busy();
    rig.pick_at_once("Connect with your profile");
    rig.at_once(Intent::Back);
    rig.at_once(Intent::OpenChat(ids::BOB));
    drop(busy);
    rig.ui.wait_idle();
    rig.ui.wait_idle();
    assert_eq!(rig.ui.conversation().map(|c| c.chat), Some(ids::BOB));
    assert_eq!(rig.ui.focus(), Focus::Composer);
}

// review F7, the same mistake with what a late answer closes
#[test]
fn a_connection_that_was_made_closes_nothing_opened_since() {
    let mut rig = rig();
    rig.act(Intent::ConnectVia(ids::CONTACT_LINK.into()));
    let busy = rig.busy();
    rig.pick_at_once("Connect with your profile");
    rig.at_once(Intent::ShowSettings);
    drop(busy);
    rig.ui.wait_idle();
    assert!(rig.notice().starts_with("Connecting"), "{}", rig.notice());
    assert_eq!(rig.sheet().title, "Settings");
}

// ---------------------------------------------------------------- lists in dialogs

// review modal.rs:400
#[test]
fn the_highlight_stays_on_the_person_when_the_list_is_sorted_anew() {
    let mut rig = rig();
    rig.open(ids::NOTES);
    let id = rig.ui.state().open.as_ref().unwrap().messages.last().unwrap().id;
    rig.act(Intent::MessageActionOn { message: id, action: MessageAction::Forward });
    let highlighted = |rig: &Rig| rig.sheet().selected_intent();
    let bob = Intent::ForwardTo(ids::BOB);
    // First on the first line, then further down.
    for newer in [ids::CAROL, ids::RUST] {
        let at = rig.sheet().lines.iter().position(|line| line.intent() == Some(&bob)).expect("Bob is offered");
        rig.act(Intent::Top);
        for _ in 0..at {
            rig.act(Intent::Down);
        }
        assert_eq!(highlighted(&rig), Some(bob.clone()));
        rig.backend.receive_text(newer, "news").unwrap();
        let first = |rig: &Rig| rig.sheet().lines.first().and_then(SheetLine::intent).cloned();
        for _ in 0..1000 {
            if first(&rig) == Some(Intent::ForwardTo(newer)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            rig.ui.wait_idle();
        }
        assert_eq!(first(&rig), Some(Intent::ForwardTo(newer)), "the list was sorted anew");
        assert_eq!(highlighted(&rig), Some(bob.clone()));
    }
    // Typing a name starts at the first match again, with every letter.
    rig.type_text("o");
    assert_eq!(rig.sheet().selected, 0);
    rig.act(Intent::Edit(TextEdit::Backspace));
    assert_eq!(rig.sheet().selected, 0);
}

// second review 3
#[test]
fn enter_meant_for_a_message_does_not_answer_a_question_that_opened_late() {
    // Each is something the user does while the link is looked up.
    let went_on = [
        vec![Intent::Focus(Focus::Conversation), Intent::Up, Intent::Up],
        vec![Intent::Focus(Focus::Conversation)],
        vec![Intent::Focus(Focus::Composer)],
        vec![Intent::FocusNext],
        vec![Intent::SelectChat(ids::CAROL)],
        vec![Intent::Message(MessageAction::Copy)],
    ];
    for steps in went_on {
        let mut rig = rig();
        rig.open(ids::BOB);
        let busy = rig.busy();
        rig.at_once(Intent::ConnectVia(ids::GROUP_LINK.into()));
        for step in &steps {
            rig.at_once(step.clone());
        }
        drop(busy);
        rig.ui.wait_idle();
        assert!(rig.ui.modals().is_empty(), "{steps:?}: {:?}", rig.ui.modals());
        assert!(rig.notice().contains("Gardening"), "{steps:?}: a notice says so: {}", rig.notice());
        rig.act(Intent::Activate);
        assert!(!rig.notice().starts_with("Connecting"), "{steps:?}: {}", rig.notice());
    }
}

// second review 3
#[test]
fn what_a_front_end_does_by_itself_is_not_the_user_going_on() {
    let mut rig = rig();
    rig.open(ids::BOB);
    let busy = rig.busy();
    rig.at_once(Intent::ConnectVia(ids::GROUP_LINK.into()));
    for own in [Intent::LoadOlder, Intent::LoadNewer, Intent::Edit(TextEdit::SetCursor(0)), Intent::Deselect, Intent::BackToWriting] {
        rig.at_once(own);
    }
    drop(busy);
    rig.ui.wait_idle();
    assert!(matches!(rig.ui.modals(), [Modal::Menu(_)]), "{:?}", rig.ui.modals());
}

// second review 7
#[test]
fn two_tags_ticked_quickly_are_both_changed() {
    let mut rig = rig();
    let tags: Vec<_> = rig.ui.state().tags.iter().map(|tag| tag.id).collect();
    assert!(tags.len() > 1);
    let has = |rig: &Rig| -> Vec<bool> {
        let row = rig.ui.state().chat(ids::RUST).unwrap();
        tags.iter().map(|tag| row.tags.contains(tag)).collect()
    };
    let before = has(&rig);
    let busy = rig.busy();
    for tag in &tags {
        rig.at_once(Intent::ToggleChatTag(ids::RUST, *tag));
    }
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!(has(&rig), before.iter().map(|had| !had).collect::<Vec<_>>());
}

// second review 7
#[test]
fn a_tag_moved_twice_quickly_moves_two_places() {
    let mut rig = rig();
    rig.app.run(|app| app.edit_tags().create(None, "Third"));
    rig.ui.wait_idle();
    let order = |rig: &Rig| -> Vec<_> { rig.ui.state().tags.iter().map(|tag| tag.id).collect() };
    let before = order(&rig);
    let last = *before.last().unwrap();
    assert!(before.len() > 2);
    let busy = rig.busy();
    rig.at_once(Intent::MoveTag(last, true));
    rig.at_once(Intent::MoveTag(last, true));
    drop(busy);
    rig.ui.wait_idle();
    assert_eq!(order(&rig).iter().position(|tag| *tag == last), Some(before.len() - 3));
}
