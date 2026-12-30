//! Reports, event lines, the reading position, profiles, servers and deleting
//! everything, driven as a front end would: intents in, drawable state out.

use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::testing::{ids, FakeBackend};
use caute_application::App;
use caute_domain::{ChatRef, GroupId, MessageId};
use caute_presentation::conversation::{ConversationView, MessageRow, Row};
use caute_presentation::modal::{Confirm, Form, Menu, Sheet, SheetKind, SheetLine};
use caute_presentation::{ClockInfo, Intent, Modal, Presenter, Screen, TextEdit};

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

fn rig_with(backend: FakeBackend) -> Rig {
    let app = App::new(backend.ports());
    let mut ui = Presenter::new(Arc::clone(&app), ClockInfo { today: "2026-12-21".into(), zone: 0.into(), now: None }, || {});
    ui.start();
    ui.wait_idle();
    Rig { backend, app, ui }
}

/// The seeded data, unlocked and on the main screen.
fn rig() -> Rig {
    let rig = rig_with(FakeBackend::seeded());
    assert_eq!(rig.ui.screen(), Screen::Main);
    rig
}

#[allow(dead_code)]
impl Rig {
    fn act(&mut self, intent: Intent) {
        self.ui.handle(intent);
        self.ui.wait_idle();
    }

    fn type_text(&mut self, text: &str) {
        self.act(Intent::Edit(TextEdit::Insert(text.into())));
    }

    /// Waits for something that comes through the event pump.
    fn until(&mut self, what: impl Fn(&Presenter) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.ui.wait_idle();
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

    fn question(&self) -> Confirm {
        match self.ui.modals().last() {
            Some(Modal::Confirm(confirm)) => confirm.clone(),
            other => panic!("expected a question, found {other:?}"),
        }
    }

    /// Activates the menu item or sheet line with this label.
    fn pick(&mut self, label: &str) {
        let index = match self.ui.modals().last() {
            Some(Modal::Menu(menu)) => menu.items.iter().position(|item| item.label.starts_with(label)),
            Some(Modal::Sheet(sheet)) => sheet.lines.iter().position(|line| match line {
                SheetLine::Action { label: l, .. } | SheetLine::Toggle { label: l, .. } => l.starts_with(label),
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

    fn notice(&self) -> String {
        self.ui.status().notice.unwrap_or_default()
    }

    fn fact(&self, label: &str) -> Option<String> {
        self.sheet().lines.into_iter().find_map(|line| match line {
            SheetLine::Fact { label: l, value } if l == label => Some(value),
            _ => None,
        })
    }

    fn actions(&self) -> Vec<String> {
        self.sheet()
            .lines
            .into_iter()
            .filter_map(|line| match line {
                SheetLine::Action { label, .. } => Some(label),
                _ => None,
            })
            .collect()
    }
}

fn labels(menu: &Menu) -> Vec<&str> {
    menu.items.iter().map(|item| item.label.as_str()).collect()
}

fn group(chat: ChatRef) -> GroupId {
    match chat {
        ChatRef::Group(group) => group,
        other => panic!("not a group: {other:?}"),
    }
}

// ---------------------------------------------------------------- reports

fn spam(rig: &Rig) -> MessageId {
    rig.backend.messages(ids::RUST).into_iter().find(|m| m.text.to_plain().contains("cheap coins")).expect("the seeded spam").id
}

#[test]
fn a_moderator_finds_reports_from_the_chat_menu_and_the_group_and_archives_them() {
    let mut rig = rig();
    let rust = group(ids::RUST);
    let reported = spam(&rig);
    // Nothing waits: the chat menu says nothing, the group's info has the entry.
    rig.act(Intent::ShowChatMenu(Some(ids::RUST)));
    assert!(!labels(&rig.menu()).iter().any(|label| label.contains("report")));
    rig.act(Intent::Back);

    rig.backend.receive_report(rust, "dave", reported, "spam", "advertising").unwrap();
    rig.backend.receive_report(rust, "erin", reported, "community", "").unwrap();
    rig.until(|ui| ui.state().chat(ids::RUST).is_some_and(|row| row.stats.reports == 2));
    // The chat list flags the group for its moderator.
    assert_eq!(rig.ui.chat_list().rows.iter().find(|row| row.chat == ids::RUST).map(|row| row.reports), Some(2));

    rig.act(Intent::ShowChatMenu(Some(ids::RUST)));
    rig.pick("2 reports");
    let sheet = rig.sheet();
    assert!(matches!(sheet.kind, SheetKind::Reports { reports: Some(ref reports), .. } if reports.len() == 2));
    assert!(sheet.title.starts_with("Member reports"), "{}", sheet.title);
    assert_eq!(
        rig.actions(),
        ["Archive all 2 reports…", "erin reported: Community guidelines violation", "dave reported: Spam"]
    );
    assert_eq!(rig.fact("Comment").as_deref(), Some("advertising"));
    assert!(sheet.lines.iter().any(|line| matches!(line, SheetLine::Fact { label, value } if label.starts_with("Message of") && value.contains("cheap coins"))));

    // One report, archived for the moderator alone.
    rig.pick("dave reported");
    assert_eq!(
        labels(&rig.menu()),
        ["Archive report", "Archive report for all moderators", "Show the reported message", "Delete report…"]
    );
    rig.pick("Archive report");
    assert_eq!(rig.notice(), "Report archived.");
    assert_eq!(rig.actions()[0], "Archive report…");
    assert!(rig.sheet().lines.iter().any(|line| matches!(line, SheetLine::Header(text) if text.ends_with("archived report"))));
    assert_eq!(rig.ui.state().chat(ids::RUST).unwrap().stats.reports, 1);
    // An archived report can only be looked at or deleted.
    rig.pick("dave reported");
    assert_eq!(labels(&rig.menu()), ["Show the reported message", "Delete report…"]);
    rig.pick("Delete report");
    assert_eq!(rig.question().title, "Delete report?");
    rig.confirm();
    assert_eq!(rig.actions(), ["Archive report…", "erin reported: Community guidelines violation"]);

    // The rest at once, after a question worded as the classic app's.
    rig.pick("Archive report…");
    let question = rig.question();
    assert_eq!((question.title.as_str(), question.text.as_str()), ("Archive all reports?", "All reports will be archived for you."));
    rig.confirm();
    assert_eq!(rig.ui.state().chat(ids::RUST).unwrap().stats.reports, 0);
    assert_eq!(rig.actions(), ["erin reported: Community guidelines violation"]);

    // From a report to the message it is about.
    rig.pick("erin reported");
    rig.pick("Show the reported message");
    assert!(rig.ui.modals().is_empty());
    let conversation = rig.conversation();
    assert_eq!(conversation.chat, ids::RUST);
    assert!(rig.messages().iter().any(|m| m.id == reported));
}

#[test]
fn the_group_info_leads_to_the_reports_and_a_member_sees_their_own() {
    let mut rig = rig();
    // A moderator: the entry is there even with nothing waiting.
    rig.act(Intent::OpenChat(ids::RUST));
    rig.act(Intent::ShowChatInfo(None));
    assert!(rig.actions().iter().any(|label| label == "Member reports…"));
    rig.pick("Member reports");
    assert_eq!(rig.sheet().lines, [SheetLine::Text("No member has reported a message.".into())]);
    rig.act(Intent::Back);
    rig.act(Intent::Back);

    // An observer reports a message and finds the report again.
    let news = group(ids::NEWS);
    let any = rig.backend.messages(ids::NEWS).last().expect("a message").id;
    rig.app.ports_for_tests().messaging.report(news, any, "spam", "not news").unwrap();
    rig.act(Intent::OpenChat(ids::NEWS));
    assert!(rig.messages().iter().all(|m| m.report.is_none()), "a report is not part of the conversation");
    rig.act(Intent::ShowChatInfo(None));
    rig.pick("Your reports to moderators");
    assert!(rig.sheet().title.starts_with("Your reports"));
    assert_eq!(rig.actions(), ["You reported: Spam"]);
    rig.pick("You reported");
    assert_eq!(labels(&rig.menu()), ["Show the reported message", "Delete report…"]);
}

// ---------------------------------------------------------------- event lines

#[test]
fn an_event_line_is_shown_as_it_arrives_with_its_member_in_the_text() {
    use caute_application::events::DomainEvent;
    use caute_domain::{Content, FormattedText, Sender};
    let mut rig = rig();
    rig.open(ids::RUST);
    // An event of a group as the gateway words it: the member is the sender
    // and is named in the text.
    let mut event = rig.backend.messages(ids::RUST).into_iter().rfind(|m| matches!(m.sender, Sender::Member { .. })).unwrap();
    event.id = MessageId(event.id.0 + 10_000);
    event.content = Content::Event;
    event.text = FormattedText::plain("bob left");
    event.sent_at.0 = "2026-12-21T23:59:00Z".into();
    event.ordered_at = event.sent_at.clone();
    rig.backend.push(DomainEvent::MessagesAdded { chat: ids::RUST, messages: vec![event.clone()] });
    rig.until(|ui| ui.conversation().is_some_and(|view| view.rows.iter().any(|row| matches!(row, Row::Message(m) if m.id == event.id))));
    let row = rig.messages().into_iter().find(|m| m.id == event.id).unwrap();
    // Nothing is put in front of the text, and nothing is guessed from it.
    assert!(row.event && row.sender.is_none());
    assert_eq!(row.text.to_plain(), "bob left");
    let preview = rig.ui.chat_list().rows.into_iter().find(|row| row.chat == ids::RUST).unwrap();
    assert!(preview.event);
    assert_eq!(preview.preview, "bob left");
    // A line about the group itself is shown the same way.
    let mut notice = event.clone();
    notice.id = MessageId(event.id.0 + 1);
    notice.text = FormattedText::plain("Delete for everyone: off");
    notice.sent_at.0 = "2026-12-21T23:59:30Z".into();
    notice.ordered_at = notice.sent_at.clone();
    rig.backend.push(DomainEvent::MessagesAdded { chat: ids::RUST, messages: vec![notice.clone()] });
    rig.until(|ui| ui.chat_list().rows.iter().any(|row| row.preview == "Delete for everyone: off"));
    assert!(rig.messages().into_iter().find(|m| m.id == notice.id).unwrap().sender.is_none());
}

// ---------------------------------------------------------------- opening at the first unread message

/// Carol's chat with `count` unread messages at its end.
fn rig_with_unread(count: usize) -> Rig {
    let mut rig = rig();
    for n in 0..count {
        rig.backend.receive_text(ids::CAROL, &format!("unread {n}")).unwrap();
    }
    rig.until(|ui| ui.state().chat(ids::CAROL).is_some_and(|row| row.stats.unread as usize == count));
    rig
}

fn unread(rig: &Rig) -> u32 {
    rig.ui.state().chat(ids::CAROL).unwrap().stats.unread
}

#[test]
fn a_long_unread_chat_opens_at_the_unread_line_and_pages_forward_as_the_user_moves_down() {
    use caute_presentation::Focus;
    let mut rig = rig_with_unread(130);
    rig.open(ids::CAROL);
    let view = rig.conversation();
    // The "unread" line is among the loaded rows, with the first unread
    // message right under it.
    let line = view.first_unread.expect("the unread line is loaded");
    assert!(matches!(&view.rows[line], Row::Unread(rule) if rule.label == "130 unread messages" && rule.short == "130 new"));
    assert!(matches!(&view.rows[line + 1], Row::Message(m) if m.text.to_plain() == "unread 0"));
    assert_eq!(rig.messages().last().unwrap().text.to_plain(), "unread 49");
    // The front end can tell that the loaded rows are not the end.
    assert!(rig.ui.state().open.as_ref().unwrap().detached);
    // Opening reads nothing; what the front end shows is read, and being in
    // the chat does not read the rest.
    assert_eq!(unread(&rig), 130);
    rig.ui.rows_shown(line..line + 21);
    rig.ui.wait_idle();
    assert_eq!(unread(&rig), 110);
    rig.act(Intent::Focus(Focus::Conversation));
    assert_eq!(unread(&rig), 110);
    rig.ui.rows_shown(0..usize::MAX);
    rig.ui.wait_idle();
    assert_eq!(unread(&rig), 80);

    // Moving down past the last loaded message loads the next page.
    rig.act(Intent::Down);
    rig.until(|ui| ui.state().open.as_ref().is_some_and(|open| open.messages.last().unwrap().text.to_plain() == "unread 99"));
    assert_eq!(unread(&rig), 80, "loaded, not yet shown");
    rig.ui.rows_shown(0..usize::MAX);
    rig.ui.wait_idle();
    assert_eq!(unread(&rig), 30);
    // A view that scrolls without a selection asks for the same thing.
    rig.act(Intent::LoadNewer);
    rig.until(|ui| ui.state().open.as_ref().is_some_and(|open| !open.detached));
    assert_eq!(rig.messages().last().unwrap().text.to_plain(), "unread 129");
    rig.ui.rows_shown(0..usize::MAX);
    rig.ui.wait_idle();
    assert_eq!(unread(&rig), 0);
    // At the end nothing more is asked of the core.
    rig.act(Intent::LoadNewer);
    assert_eq!(rig.messages().last().unwrap().text.to_plain(), "unread 129");
}

#[test]
fn the_end_key_and_sending_go_to_the_newest_messages_of_a_long_unread_chat() {
    use caute_presentation::Focus;
    let mut rig = rig_with_unread(130);
    rig.open(ids::CAROL);
    rig.act(Intent::Focus(Focus::Conversation));
    rig.act(Intent::Up);
    // End: the newest page; shown there, everything is read.
    rig.act(Intent::Bottom);
    rig.until(|ui| ui.state().open.as_ref().is_some_and(|open| !open.detached));
    assert_eq!(rig.messages().last().unwrap().text.to_plain(), "unread 129");
    let rows = rig.conversation().rows.len();
    rig.ui.rows_shown(rows - 10..rows);
    rig.ui.wait_idle();
    assert_eq!(unread(&rig), 0);

    // Writing from the unread line also ends up at the end, with the message.
    let mut rig = rig_with_unread(130);
    rig.open(ids::CAROL);
    rig.act(Intent::Focus(Focus::Composer));
    rig.type_text("I will read all that later");
    rig.act(Intent::Activate);
    rig.until(|ui| ui.state().open.as_ref().is_some_and(|open| !open.detached));
    assert_eq!(rig.messages().last().unwrap().text.to_plain(), "I will read all that later");
    assert!(rig.conversation().first_unread.is_none(), "what was unread has been answered");
}

// ---------------------------------------------------------------- profiles

#[test]
fn a_profile_can_be_deleted_from_this_device_only() {
    let mut rig = rig();
    rig.act(Intent::ShowProfiles);
    rig.act(Intent::ConfirmDeleteProfile(ids::WORK));
    rig.confirm();
    rig.pick("Local profile data only");
    assert_eq!(rig.notice(), "The profile work was deleted from this device.");
    assert_eq!(rig.backend.deleted_profiles(), [(ids::WORK, false)]);
    assert!(rig.ui.state().profiles.iter().all(|p| p.id != ids::WORK));
}

#[test]
fn hiding_and_showing_a_profile_are_two_different_requests() {
    let mut rig = rig();
    rig.act(Intent::ShowProfiles);
    rig.act(Intent::ShowHideProfile(ids::WORK));
    rig.type_text("secret");
    rig.act(Intent::Activate);
    rig.type_text("secret");
    rig.act(Intent::Activate);
    assert!(rig.notice().starts_with("The profile is hidden"));
    // The wrong password does not show it again - and does not hide it "again" either.
    rig.act(Intent::ShowUnhideProfile(ids::WORK));
    rig.type_text("wrong");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "Wrong profile password.");
    rig.act(Intent::Back);
    rig.act(Intent::ShowUnhideProfile(ids::WORK));
    rig.type_text("secret");
    rig.act(Intent::Activate);
    assert_eq!(rig.notice(), "The profile is shown in the list again.");
}

// ---------------------------------------------------------------- servers

#[test]
fn a_server_with_two_hosts_is_named_by_the_first_and_offers_its_onion_address() {
    use caute_presentation::{SettingsIntent, SettingsPage};
    let mut rig = rig();
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Servers)));
    let sheet = rig.sheet();
    // The row shows the host, never the whole address with its key.
    let row = sheet.lines.iter().find_map(|line| match line {
        SheetLine::Action { label, hint, .. } if label == "smp1.simplex.im" => Some(hint.clone()),
        _ => None,
    });
    assert_eq!(row.as_deref(), Some("preset · in use · also .onion"));
    assert!(!sheet.lines.iter().any(|line| matches!(line, SheetLine::Action { label, .. } if label.contains(',') || label.contains("://"))));
    rig.pick("smp1.simplex.im");
    assert_eq!(rig.menu().title, "smp1.simplex.im");
    assert_eq!(labels(&rig.menu()), ["Do not use for new connections", "Test the server", "Copy the address", "Copy the onion address"]);
    rig.pick("Copy the onion address");
    assert_eq!(rig.backend.clipboard_text().as_deref(), Some("smp1examplexyz.onion"));
    // A server with one host has nothing more to offer.
    rig.pick("smp2.simplex.im");
    assert_eq!(labels(&rig.menu()), ["Do not use for new connections", "Test the server", "Copy the address"]);
}

// ---------------------------------------------------------------- deleting everything

#[test]
fn deleting_the_database_asks_as_the_classic_app_does_and_starts_over() {
    use caute_presentation::{SettingsIntent, SettingsPage, UnlockStage};
    let mut rig = rig();
    rig.open(ids::BOB);
    rig.act(Intent::Settings(SettingsIntent::Show(SettingsPage::Database)));
    assert!(rig.sheet().lines.iter().any(|line| matches!(line, SheetLine::Action { label, danger: true, .. } if label == "Delete database…")));
    rig.pick("Delete database");
    let question = rig.question();
    assert!(question.danger);
    assert_eq!(question.title, "Delete chat profile?");
    assert_eq!(question.text, "This action cannot be undone - your profile, contacts, messages and files will be irreversibly lost.");
    assert_eq!(question.confirm_label, "Delete");
    // Declined: nothing happens.
    rig.act(Intent::Back);
    assert!(rig.backend.is_open() && rig.ui.screen() == Screen::Main);

    rig.pick("Delete database");
    rig.confirm();
    // Everything is gone and the first start follows: a passphrase for a new database.
    rig.until(|ui| matches!(ui.screen(), Screen::Unlock(view) if matches!(view.stage, UnlockStage::NewDatabase { repeat: false, .. })));
    assert!(rig.ui.modals().is_empty());
    assert!(!rig.backend.is_open() && !rig.backend.is_started());
    assert!(rig.ui.state().chats.is_empty() && rig.ui.state().profiles.is_empty() && rig.ui.state().open.is_none());
    assert!(rig.backend.chat(ids::BOB).is_none());
    assert!(rig.notice().starts_with("Chat database deleted"));
    // An empty passphrase twice: an unencrypted database, then the first profile.
    rig.act(Intent::Activate);
    rig.act(Intent::Activate);
    rig.until(|ui| matches!(ui.screen(), Screen::FirstProfile(_)));
    assert!(rig.backend.is_open());
}
