//! Settings, the database, dialogs and late answers, driven as a front end
//! would against the in-memory backend.

use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use sx_application::ports::{ChatLifetime, NetworkSettings, PrivateRouting};
use sx_application::testing::{ids, FakeBackend};
use sx_application::App;
use sx_domain::ChatRef;
use sx_presentation::files::{FolderEntry, Folders};
use sx_presentation::modal::{Confirm, Sheet, SheetLine};
use sx_presentation::{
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
    let clock = ClockInfo { today: "2026-12-21".into(), offset_minutes: 0, now: None };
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
