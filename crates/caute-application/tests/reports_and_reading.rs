//! Use cases of reports, reading position, profiles, typed mentions and deleting everything, against the in-memory backend.
#![cfg(feature = "testing")]

use std::sync::Arc;

use caute_application::events::DomainEvent;
use caute_application::testing::{ids, FakeBackend};
use caute_application::usecases::reports::{can_archive, Archive};
use caute_application::{App, AppError};
use caute_domain::{ChatRef, Content, GroupId, Message, Role};

fn loaded() -> (FakeBackend, Arc<App>) {
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.store().dispatch(&DomainEvent::Profiles(app.ports_for_tests().profiles.list().unwrap()));
    app.load_chat_list().execute().unwrap();
    (backend, app)
}

fn pump(backend: &FakeBackend, app: &App) {
    for event in backend.drain() {
        app.store().dispatch(&event);
    }
}

fn refused<T: std::fmt::Debug>(result: Result<T, AppError>) -> String {
    match result {
        Err(AppError::NotAllowed(text)) => text,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn group(chat: ChatRef) -> GroupId {
    match chat {
        ChatRef::Group(group) => group,
        other => panic!("not a group: {other:?}"),
    }
}

fn spam(backend: &FakeBackend, chat: ChatRef) -> Message {
    backend.messages(chat).into_iter().find(|m| m.text.to_plain().contains("cheap")).expect("the seeded spam")
}

// ---------------------------------------------------------------- reports

#[test]
fn a_moderator_reads_archives_and_deletes_the_reports_of_members() {
    let (backend, app) = loaded();
    let rust = group(ids::RUST);
    let reported = spam(&backend, ids::RUST);
    let before = backend.messages(ids::RUST).len();
    let first = backend.receive_report(rust, "dave", reported.id, "spam", "advertising").unwrap();
    let second = backend.receive_report(rust, "erin", reported.id, "other", "").unwrap();
    pump(&backend, &app);

    // Reports raise the chat's counter and stay out of the conversation.
    assert_eq!(app.store().read(|s| s.chat(ids::RUST).unwrap().stats.reports), 2);
    assert_eq!(backend.messages(ids::RUST).len(), before);

    let reports = app.load_reports().execute(rust).unwrap();
    assert_eq!(reports.iter().map(|r| r.id).collect::<Vec<_>>(), [first.id, second.id]);
    assert_eq!(reports[0].content, Content::Report { reason: "spam".into() });
    assert_eq!(reports[0].text.to_plain(), "advertising");
    let quote = reports[0].quote.as_ref().expect("a report quotes the reported message");
    assert_eq!((quote.message, quote.text.as_str()), (Some(reported.id), reported.text.to_plain().as_str()));

    // One archived: still listed, marked, no longer counted.
    let left = app.archive_reports().execute(rust, Archive::Chosen { reports: vec![first.id], for_all_moderators: false }).unwrap();
    assert!(left[0].deletion.is_some() && left[1].deletion.is_none());
    assert_eq!(app.store().read(|s| s.chat(ids::RUST).unwrap().stats.reports), 1);
    assert!(!can_archive(Role::Admin, &left[0]) && can_archive(Role::Admin, &left[1]));

    let left = app.archive_reports().execute(rust, Archive::All).unwrap();
    assert!(left.iter().all(|report| report.deletion.is_some()));
    assert_eq!(app.store().read(|s| s.chat(ids::RUST).unwrap().stats.reports), 0);

    let left = app.delete_reports().execute(rust, &[first.id]).unwrap();
    assert_eq!(left.iter().map(|r| r.id).collect::<Vec<_>>(), [second.id]);
}

#[test]
fn a_member_sees_only_their_own_report_and_cannot_archive() {
    let (backend, app) = loaded();
    let news = group(ids::NEWS);
    let any = backend.messages(ids::NEWS).into_iter().next_back().expect("a message to report");
    let before = backend.messages(ids::NEWS).len();
    app.ports_for_tests().messaging.report(news, any.id, "spam", "not news").unwrap();
    // The reporter's report is not in the conversation either, now or after a restart.
    assert_eq!(backend.messages(ids::NEWS).len(), before);
    let reports = app.load_reports().execute(news).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].sender, caute_domain::Sender::Me);
    // Their own report does not count as waiting for them.
    assert_eq!(app.store().read(|s| s.chat(ids::NEWS).unwrap().stats.reports), 0);
    assert!(!can_archive(Role::Observer, &reports[0]) && !can_archive(Role::Owner, &reports[0]));
    let why = refused(app.archive_reports().execute(news, Archive::All));
    assert!(why.contains("moderators"), "{why}");
    // But they may delete it from their device.
    assert!(app.delete_reports().execute(news, &[reports[0].id]).unwrap().is_empty());
    // A chat that is not a group has no reports.
    assert!(app.load_reports().execute(GroupId(999)).is_err());
}

// ---------------------------------------------------------------- opening at the first unread message

/// Carol's chat with `count` unread messages at its end.
fn many_unread(count: usize) -> (FakeBackend, Arc<App>, usize) {
    let (backend, app) = loaded();
    let before = backend.messages(ids::CAROL).len();
    for n in 0..count {
        backend.receive_text(ids::CAROL, &format!("unread {n}")).unwrap();
    }
    pump(&backend, &app);
    assert_eq!(app.store().read(|s| s.chat(ids::CAROL).unwrap().stats.unread) as usize, count);
    (backend, app, before)
}

fn open_state(app: &App) -> caute_application::state::OpenChat {
    app.store().read(|s| s.open.clone().expect("a chat is open"))
}

fn unread(app: &App) -> u32 {
    app.store().read(|s| s.chat(ids::CAROL).unwrap().stats.unread)
}

#[test]
fn a_chat_with_more_unread_than_a_page_opens_at_the_first_and_reads_only_what_is_shown() {
    use caute_application::usecases::chats::PAGE;
    let page = PAGE as usize;
    let (backend, app, before) = many_unread(130);
    app.open_chat().execute(ids::CAROL).unwrap();
    let open = open_state(&app);
    // What was there before (less than a page) and one page of the unread.
    assert_eq!(open.messages.len(), before + page);
    assert_eq!(open.first_unread, Some(open.messages[before].id));
    assert_eq!(open.messages[before].text.to_plain(), "unread 0");
    assert!(open.detached && open.reached_start && !open.loading);
    // Loading reads nothing; what the front end reports shown is read,
    // here, in the list and in the core.
    assert_eq!(unread(&app), 130);
    let shown: Vec<_> = open.messages[before..before + 20].iter().map(|m| m.id).collect();
    app.mark_shown_read().execute(ids::CAROL, &shown).unwrap();
    assert!(open_state(&app).messages[before..before + 20].iter().all(|m| !m.is_unread()));
    assert!(open_state(&app).messages[before + 20].is_unread());
    assert_eq!(unread(&app), 110);
    assert_eq!(backend.chat(ids::CAROL).unwrap().stats.unread, 110);
    // Shown twice is read once.
    app.mark_shown_read().execute(ids::CAROL, &shown).unwrap();
    assert_eq!(unread(&app), 110);
    let rest: Vec<_> = open_state(&app).messages.iter().map(|m| m.id).collect();
    app.mark_shown_read().execute(ids::CAROL, &rest).unwrap();
    assert_eq!(unread(&app), 80, "detached: the end is not shown, so the chat stays unread");

    // A message that arrives now is not put after a gap; it only counts.
    backend.receive_text(ids::CAROL, "the newest").unwrap();
    pump(&backend, &app);
    assert_eq!(open_state(&app).messages.len(), before + page);
    assert_eq!(unread(&app), 81);

    // Paging forward loads the next page, unread until shown...
    app.load_newer().execute().unwrap();
    let open = open_state(&app);
    assert_eq!(open.messages.len(), before + 2 * page);
    assert!(open.detached && open.messages.windows(2).all(|pair| pair[0].id < pair[1].id));
    assert_eq!(unread(&app), 81);
    // ... and the last one attaches the conversation to its end; shown to
    // its newest message, the chat is read.
    app.load_newer().execute().unwrap();
    let open = open_state(&app);
    assert!(!open.detached);
    assert_eq!(open.messages.last().unwrap().text.to_plain(), "the newest");
    let all: Vec<_> = open.messages.iter().map(|m| m.id).collect();
    app.mark_shown_read().execute(ids::CAROL, &all).unwrap();
    assert_eq!((unread(&app), backend.chat(ids::CAROL).unwrap().stats.unread), (0, 0));
    assert!(!app.store().read(|s| s.chat(ids::CAROL).unwrap().is_unread()));
    // Attached: new messages are shown as they come, and nothing more is loaded.
    backend.receive_text(ids::CAROL, "one more").unwrap();
    pump(&backend, &app);
    assert_eq!(open_state(&app).messages.last().unwrap().text.to_plain(), "one more");
    let loaded = open_state(&app).messages.len();
    app.load_newer().execute().unwrap();
    assert_eq!(open_state(&app).messages.len(), loaded);
}

#[test]
fn asking_for_the_end_loads_the_newest_page_and_showing_it_reads_everything() {
    use caute_application::usecases::chats::PAGE;
    let (backend, app, _) = many_unread(130);
    app.open_chat().execute(ids::CAROL).unwrap();
    let first_unread = open_state(&app).first_unread;
    app.open_latest().execute(ids::CAROL).unwrap();
    let open = open_state(&app);
    assert_eq!(open.messages.len(), PAGE as usize);
    assert_eq!(open.messages.last().unwrap().text.to_plain(), "unread 129");
    assert!(!open.detached && !open.reached_start);
    // Where the user had left off is still known, for the "unread" line.
    assert_eq!(open.first_unread, first_unread);
    assert_eq!(unread(&app), 130, "loading reads nothing");
    let newest = vec![open.messages.last().unwrap().id];
    app.mark_shown_read().execute(ids::CAROL, &newest).unwrap();
    assert_eq!((unread(&app), backend.chat(ids::CAROL).unwrap().stats.unread), (0, 0));
}

#[test]
fn a_jump_back_in_time_detaches_the_conversation_until_it_is_paged_to_its_end() {
    let (backend, app) = loaded();
    app.open_chat().execute(ids::BOB).unwrap();
    assert!(!open_state(&app).detached);
    let old = backend.messages(ids::BOB)[5].id;
    app.jump_to_message().execute(ids::BOB, old).unwrap();
    assert!(open_state(&app).detached);
    // A failure leaves the conversation as it was, not "loading".
    backend.fail_next(AppError::Core("database is busy".into()));
    assert!(app.load_newer().execute().is_err());
    assert!(!open_state(&app).loading && open_state(&app).detached);
    for _ in 0..5 {
        app.load_newer().execute().unwrap();
    }
    let open = open_state(&app);
    assert!(!open.detached);
    assert_eq!(open.messages.last().map(|m| m.id), backend.messages(ids::BOB).last().map(|m| m.id));
}

// ---------------------------------------------------------------- profiles

#[test]
fn hiding_and_showing_a_profile_each_have_their_own_call_and_rule() {
    use caute_application::usecases::profiles::ProfileDeletion;
    let (backend, app) = loaded();
    let hidden = |app: &App, id| app.ports_for_tests().profiles.list().unwrap().into_iter().find(|p| p.id == id).unwrap().hidden;
    assert!(refused(app.hide_profile().hide(ids::WORK, "")).contains("password"));
    assert!(refused(app.hide_profile().unhide(ids::WORK, "x")).contains("not hidden"));
    assert!(app.hide_profile().hide(ids::WORK, "secret").unwrap().hidden);
    assert!(refused(app.hide_profile().hide(ids::WORK, "other")).contains("hidden already"));
    // The wrong password is the core's refusal; the right one shows it again.
    assert_eq!(app.hide_profile().unhide(ids::WORK, "wrong"), Err(AppError::Core("Wrong profile password.".into())));
    assert!(hidden(&app, ids::WORK));
    assert!(!app.hide_profile().unhide(ids::WORK, "secret").unwrap().hidden);
    // One profile has to stay visible.
    app.hide_profile().hide(ids::WORK, "secret").unwrap();
    assert!(refused(app.hide_profile().hide(ids::ALICE, "secret")).contains("at least one visible"));

    // Hidden again with another password.
    app.hide_profile().unhide(ids::WORK, "secret").unwrap();
    assert!(app.hide_profile().hide(ids::WORK, "again").unwrap().hidden);
    assert!(app.hide_profile().unhide(ids::WORK, "secret").is_err(), "the old password does not show it");
    assert!(hidden(&app, ids::WORK));

    // A hidden profile is deleted with its password, here from this device only.
    assert!(refused(app.delete_profile().execute(ids::WORK, None, ProfileDeletion::LocalOnly)).contains("password"));
    app.delete_profile().execute(ids::WORK, Some("again"), ProfileDeletion::LocalOnly).unwrap();
    assert_eq!(backend.deleted_profiles(), [(ids::WORK, false)]);
}

#[test]
fn deleting_the_active_profile_switches_to_another_visible_one_first() {
    use caute_application::usecases::profiles::ProfileDeletion;
    let (backend, app) = loaded();
    app.delete_profile().execute(ids::ALICE, None, ProfileDeletion::WithServerData).unwrap();
    assert_eq!(backend.deleted_profiles(), [(ids::ALICE, true)]);
    let state = app.store().snapshot();
    assert_eq!(state.active_profile().map(|p| p.id), Some(ids::WORK));
    assert!(state.profiles.iter().all(|p| p.id != ids::ALICE));
    // The last visible profile stays.
    assert!(refused(app.delete_profile().execute(ids::WORK, None, ProfileDeletion::WithServerData)).contains("only visible profile"));
    assert!(app.delete_profile().execute(caute_domain::ProfileId(99), None, ProfileDeletion::LocalOnly).is_err());
}

// ---------------------------------------------------------------- mentions typed by hand

mod typed_mentions {
    use super::*;
    use caute_application::ports::Outgoing;
    use caute_application::usecases::messages::{mentions, MAX_MENTIONS};
    use caute_domain::{Format, FormattedText, Member, MemberId, MemberStatus, Span};

    fn member(id: i64, name: &str, status: MemberStatus) -> Member {
        Member { image: None, id: MemberId(id), display_name: name.into(), profile_name: name.into(), role: Role::Member, status, blocked_by_me: false, blocked_for_all: false }
    }

    /// Text as the core's markdown reads it: the names are the mentions.
    fn text(names: &[&str]) -> FormattedText {
        let mut spans = vec![Span { text: "hello ".into(), format: Format::Plain }];
        for name in names {
            let written = if name.contains(' ') { format!("@'{name}'") } else { format!("@{name}") };
            spans.push(Span { text: written, format: Format::Mention { member: (*name).into() } });
            spans.push(Span { text: " ".into(), format: Format::Plain });
        }
        FormattedText(spans)
    }

    fn members() -> Vec<Member> {
        vec![
            member(1, "bob", MemberStatus::Active),
            member(2, "Bo Peep", MemberStatus::Active),
            member(3, "sam", MemberStatus::Active),
            member(4, "sam", MemberStatus::Active),
            member(5, "gone", MemberStatus::Left),
            member(6, "carol", MemberStatus::Connecting),
            member(7, "dan", MemberStatus::Active),
        ]
    }

    #[test]
    fn a_name_is_a_mention_when_exactly_one_current_member_has_it() {
        let found = mentions(&text(&["bob", "Bo Peep", "carol"]), &members(), &[]);
        assert_eq!(found, [("bob".to_owned(), MemberId(1)), ("Bo Peep".to_owned(), MemberId(2)), ("carol".to_owned(), MemberId(6))]);
        // Case matters, a past member is nobody, and a shared name names nobody.
        assert!(mentions(&text(&["Bob", "gone", "sam", "nobody"]), &members(), &[]).is_empty());
        // Named twice, mentioned once.
        assert_eq!(mentions(&text(&["bob", "bob"]), &members(), &[]).len(), 1);
    }

    /// Review F11: the alias is only how the user sees the member.
    #[test]
    fn a_typed_name_is_the_members_own_not_the_alias() {
        let robert = Member { profile_name: "robert".into(), ..member(1, "Bobby", MemberStatus::Active) };
        let found = mentions(&text(&["Bobby", "robert"]), &[robert], &[]);
        assert_eq!(found, [("robert".to_owned(), MemberId(1))]);
    }

    #[test]
    fn what_was_picked_from_the_popup_is_kept_and_the_number_is_limited() {
        // Picked: this "sam" is meant, though two members have the name.
        let picked = [("sam".to_owned(), MemberId(4))];
        assert_eq!(mentions(&text(&["sam", "bob"]), &members(), &picked), [("sam".to_owned(), MemberId(4)), ("bob".to_owned(), MemberId(1))]);
        // A pick whose name is no longer in the text is dropped.
        assert_eq!(mentions(&text(&["bob"]), &members(), &picked), [("bob".to_owned(), MemberId(1))]);
        let many = mentions(&text(&["bob", "Bo Peep", "carol", "dan"]), &members(), &[]);
        assert_eq!(many.len(), MAX_MENTIONS);
        assert!(many.iter().all(|(name, _)| name != "dan"));
    }

    #[test]
    fn a_typed_name_goes_out_as_a_mention_in_a_group_only() {
        let (backend, app) = loaded();
        let rust = group(ids::RUST);
        let bob = app.ports_for_tests().groups.members(rust).unwrap().into_iter().find(|m| m.display_name == "bob").expect("bob is a member");
        app.open_chat().execute(ids::RUST).unwrap();
        // Typed by hand: no mention was picked.
        app.send_message().execute(ids::RUST, Outgoing { text: "@bob have a look, @nobody too".into(), ..Outgoing::default() }).unwrap();
        assert_eq!(backend.last_sent_mentions(), [("bob".to_owned(), bob.id)]);
        assert_eq!(backend.last_text(ids::RUST).as_deref(), Some("@bob have a look, @nobody too"));
        // No @: the member list is not even asked for.
        backend.fail_next(AppError::Core("the member list is not available".into()));
        assert!(app.ports_for_tests().groups.members(rust).is_err());
        app.send_message().execute(ids::RUST, Outgoing { text: "plain".into(), ..Outgoing::default() }).unwrap();
        assert!(backend.last_sent_mentions().is_empty());
        // In a direct chat an @name is only text.
        app.send_message().execute(ids::BOB, Outgoing { text: "@bob hello".into(), ..Outgoing::default() }).unwrap();
        assert!(backend.last_sent_mentions().is_empty());
    }
}

// ---------------------------------------------------------------- deleting everything

#[test]
fn deleting_all_data_stops_the_chat_empties_the_state_and_leaves_a_new_database_to_create() {
    use caute_application::state::Phase;
    let backend = FakeBackend::seeded();
    let app = App::new(backend.ports());
    app.unlock().execute(None, false).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Running);
    app.open_chat().execute(ids::BOB).unwrap();

    // A failure loses nothing: the chat runs on.
    backend.fail_next(AppError::Core("the disk is busy".into()));
    assert!(app.delete_all_data().execute().is_err());
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::Running);
    assert!(backend.is_started() && backend.chat(ids::BOB).is_some());

    app.delete_all_data().execute().unwrap();
    let state = app.store().snapshot();
    assert_eq!(state.phase, Phase::Locked);
    assert!(state.chats.is_empty() && state.profiles.is_empty() && state.tags.is_empty() && state.open.is_none());
    assert!(!backend.is_started() && !backend.is_open());
    assert!(!app.ports_for_tests().database.exists() && app.unlock().is_new_database());
    // The port itself refuses while the chat runs or nothing is open.
    assert!(app.ports_for_tests().reset.delete_all().is_err());

    // Starting over: a new database with its own passphrase, and no profile yet.
    app.unlock().create(Some("new-pass")).unwrap();
    assert_eq!(app.store().read(|s| s.phase.clone()), Phase::NoProfile);
    assert_eq!(backend.passphrase(), "new-pass");
    assert!(app.ports_for_tests().profiles.list().unwrap().is_empty());
    app.shutdown();
}
