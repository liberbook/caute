//! End to end against the real chat core and the public SimpleX servers:
//! two fresh profiles in two scratch folders talk to each other, driven
//! through the application's port traits only.
//!
//! It needs the network and takes a few minutes, so it is ignored by default:
//!
//! ```text
//! CAUTE_E2E_DIR=/some/empty/scratch/dir cargo test -p caute-gateway --test e2e -- --ignored --nocapture
//! ```
//!
//! `CAUTE_E2E_DIR` must not hold a database; the test refuses to run otherwise,
//! so it cannot be pointed at real data. `SIMPLEX_LIB` overrides the core.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use caute_application::events::{DomainEvent, Occurrence};
use caute_application::ports::{
    Attachment, AttachmentKind, ChatLifetime, ConditionsAcceptance, ConsoleKind, GroupDetails, LinkPlan, OpenOutcome,
    Outgoing, OwnProfile, Page, PrivacyChange, PrivateRouting, ServerKind, UserServer,
};
use caute_application::state::Phase;
use caute_application::testing::FakeBackend;
use caute_application::{App, AppError};
use caute_domain::{
    Allow, Chat, ChatKind, ChatRef, ContactFeature, ContactId, ContactPreferencesUpdate, Content, DeleteMode, Delivery,
    FileTransfer, GroupFeature, GroupPreferences, MemberStatus, Message, ProfileId, Reaction, Role, Sender,
    TransferState,
};
use caute_gateway::{CoreGateway, CorePorts, GatewayConfig, NetworkConfig, RtsOptions};

const CONNECT: Duration = Duration::from_secs(120);
const MESSAGE: Duration = Duration::from_secs(60);
const TRANSFER: Duration = Duration::from_secs(300);

/// One side of the conversation: a gateway on its own data folder, with a
/// thread that reads its events as the application's pump does.
struct Peer {
    name: &'static str,
    data_dir: PathBuf,
    ports: CorePorts,
    events: Arc<Mutex<Vec<DomainEvent>>>,
    stopping: Arc<AtomicBool>,
    pump: Option<JoinHandle<()>>,
    profile: ProfileId,
}

impl Peer {
    fn new(name: &'static str, root: &Path, core_lib: &Path, encrypt_local_files: bool, network: Option<NetworkConfig>) -> Self {
        let data_dir = root.join(name);
        let mut config = test_config(&data_dir, core_lib);
        config.encrypt_local_files = encrypt_local_files;
        config.network = network;
        let gateway = CoreGateway::new(config);
        Self {
            name,
            data_dir,
            ports: gateway.ports(),
            events: Arc::default(),
            stopping: Arc::default(),
            pump: None,
            profile: ProfileId(0),
        }
    }

    fn start_pump(&mut self) {
        let (ports, events, stopping, name) = (self.ports.clone(), self.events.clone(), self.stopping.clone(), self.name);
        self.pump = Some(std::thread::spawn(move || {
            while !stopping.load(Ordering::Relaxed) {
                match ports.events.next(Duration::from_millis(250)) {
                    Ok(Some(Occurrence { event, .. })) => {
                        println!("      <{name}> {}", brief(&event));
                        events.lock().unwrap().push(event);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        println!("      <{name}> event error: {error}");
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            }
        }));
    }

    fn stop_pump(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
    }

    /// The number of events seen so far; waits start from such a mark so an
    /// event that arrives before the wait begins is not missed.
    fn mark(&self) -> usize {
        self.events.lock().unwrap().len()
    }

    /// Waits for an event after `mark` that `pick` accepts.
    fn wait<T>(&self, mark: usize, timeout: Duration, what: &str, mut pick: impl FnMut(&DomainEvent) -> Option<T>) -> Result<T, String> {
        let deadline = Instant::now() + timeout;
        let mut checked = mark;
        loop {
            {
                let events = self.events.lock().unwrap();
                while checked < events.len() {
                    if let Some(found) = pick(&events[checked]) {
                        return Ok(found);
                    }
                    checked += 1;
                }
            }
            if Instant::now() >= deadline {
                return Err(format!("{}: no `{what}` within {} s", self.name, timeout.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn wait_message(&self, mark: usize, chat: ChatRef, what: &str, mut accept: impl FnMut(&Message) -> bool) -> Result<Message, String> {
        self.wait(mark, MESSAGE, what, |event| match event {
            DomainEvent::MessagesAdded { chat: c, messages } if *c == chat => messages.iter().find(|m| accept(m)).cloned(),
            DomainEvent::MessageChanged { chat: c, message } if *c == chat && accept(message) => Some(message.clone()),
            // The first message of a chat the application did not show yet
            // arrives inside the chat's row.
            DomainEvent::ChatChanged(row) if row.chat == chat => row.last.clone().filter(|m| accept(m)),
            _ => None,
        })
    }

    fn files_dir(&self) -> PathBuf {
        self.data_dir.join("simplex_v1_files")
    }
}

fn test_config(data_dir: &Path, core_lib: &Path) -> GatewayConfig {
    let mut config = GatewayConfig::new(data_dir);
    config.core_lib = core_lib.to_owned();
    // A small heap is enough for a test and keeps two cores light.
    config.rts = RtsOptions { allocation_area_mb: 16, heap_mb: 0, nonmoving_gc: true };
    config.video_tool = ffmpeg();
    config
}

/// `ffmpeg`, when this machine has it: the optional helper for video previews.
fn ffmpeg() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':').map(|dir| Path::new(dir).join("ffmpeg")).find(|program| program.is_file())
}

/// The scratch folder and the core to test with.
fn environment() -> (PathBuf, PathBuf) {
    let root = PathBuf::from(std::env::var_os("CAUTE_E2E_DIR").expect("set CAUTE_E2E_DIR to an empty scratch folder"));
    let core_lib = std::env::var_os("SIMPLEX_LIB").map_or_else(|| PathBuf::from(GatewayConfig::DEFAULT_CORE_LIB), PathBuf::from);
    (root, core_lib)
}

fn assert_fresh(folder: &Path) {
    assert!(
        !folder.join("simplex_v1_chat.db").exists(),
        "{} already holds a database; these tests only run on a fresh scratch folder",
        folder.display()
    );
}

fn brief(event: &DomainEvent) -> String {
    match event {
        DomainEvent::ChatChanged(chat) => format!("ChatChanged {:?} {:?} \"{}\" unread={}", chat.chat, chat.kind, chat.title, chat.stats.unread),
        DomainEvent::ChatRemoved { chat, replaced_by } => format!("ChatRemoved {chat:?} -> {replaced_by:?}"),
        DomainEvent::MessagesAdded { chat, messages } => {
            let texts: Vec<String> = messages.iter().map(|m| m.text.to_plain()).collect();
            format!("MessagesAdded {chat:?} {texts:?}")
        }
        DomainEvent::MessageChanged { chat, message } => format!(
            "MessageChanged {chat:?} #{} \"{}\" {:?} edited={} deleted={} reactions={} file={:?}",
            message.id,
            message.text.to_plain(),
            message.delivery,
            message.edited,
            message.deletion.is_some(),
            message.reactions.len(),
            message.file.as_ref().map(|f| &f.state)
        ),
        DomainEvent::MessagesRemoved { chat, ids } => format!("MessagesRemoved {chat:?} {ids:?}"),
        DomainEvent::FileProgress { file, state, .. } => format!("FileProgress file {file} {state:?}"),
        DomainEvent::Network { connected, total } => format!("Network {connected}/{total}"),
        other => format!("{other:?}").chars().take(100).collect(),
    }
}

/// Runs the steps, prints one line per step, and remembers which failed.
#[derive(Default)]
struct Report {
    passed: Vec<String>,
    failed: Vec<(String, String)>,
}

impl Report {
    fn step<T>(&mut self, name: &str, run: impl FnOnce() -> Result<T, String>) -> Option<T> {
        println!("--- {name}");
        let started = Instant::now();
        match run() {
            Ok(value) => {
                println!("[PASS] {name} ({:.1} s)", started.elapsed().as_secs_f32());
                self.passed.push(name.to_owned());
                Some(value)
            }
            Err(reason) => {
                println!("[FAIL] {name}: {reason}");
                self.failed.push((name.to_owned(), reason));
                None
            }
        }
    }
}

fn text<E: std::fmt::Display>(error: E) -> String {
    error.to_string()
}

fn need<T: Clone>(value: &Option<T>, what: &str) -> Result<T, String> {
    value.clone().ok_or_else(|| format!("skipped: an earlier step did not produce {what}"))
}

fn check(condition: bool, what: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(what.to_owned())
    }
}

/// Bytes that do not compress and are the same on every run.
fn noise(length: usize, mut seed: u64) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(length);
    while bytes.len() < length {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        bytes.extend_from_slice(&seed.to_le_bytes());
    }
    bytes.truncate(length);
    bytes
}

fn direct_ready(event: &DomainEvent) -> Option<ContactId> {
    match event {
        DomainEvent::ChatChanged(Chat { chat: ChatRef::Direct(contact), kind: ChatKind::Direct { ready: true }, .. }) => Some(*contact),
        _ => None,
    }
}

fn outgoing(text: &str) -> Outgoing {
    Outgoing { text: text.to_owned(), ..Outgoing::default() }
}

/// Sends `original` from one side and receives it on the other; the received
/// bytes, read through `LocalFiles`, must be the original's.
fn transfer(from: &Peer, to: &Peer, from_chat: ChatRef, to_chat: ChatRef, original: &Path, caption: &str) -> Result<(), String> {
    let expected = std::fs::read(original).map_err(text)?;
    let mark_to = to.mark();
    let mark_from = from.mark();
    let message = Outgoing {
        text: caption.to_owned(),
        attachment: Some(Attachment { path: original.to_owned(), kind: AttachmentKind::File }),
        ..Outgoing::default()
    };
    let sent = from.ports.messaging.send(from_chat, message).map_err(text)?;
    let sent_file = sent.first().and_then(|m| m.file.clone()).ok_or("the sent message has no file")?;
    println!("      sent as {:?}, stored as {:?}, encrypted: {}", sent_file.name, sent_file.local_path, sent_file.encryption.is_some());
    check(std::fs::read(original).map_err(text)? == expected, "the original file was changed by sending it")?;
    let stored = from.files_dir().join(sent_file.local_path.clone().ok_or("the sent file has no local path")?);
    check(stored.is_file() && stored != original, "the file was not copied into the sender's files folder")?;

    let offered = to.wait_message(mark_to, to_chat, "message with an offered file", |m| {
        m.text.to_plain() == caption && m.file.as_ref().is_some_and(FileTransfer::can_receive)
    })?;
    let offered_file = offered.file.clone().ok_or("no file")?;
    check(offered_file.size == expected.len() as u64, "the offered size differs from the file's")?;
    let mark_receive = to.mark();
    to.ports.transfers.receive(offered_file.id).map_err(text)?;
    let received = to.wait(mark_receive, TRANSFER, "received file", |event| match event {
        DomainEvent::MessageChanged { message, .. } if message.id == offered.id => {
            let file = message.file.clone()?;
            match &file.state {
                TransferState::Complete => Some(Ok(file)),
                TransferState::Failed { reason, temporary: false } => Some(Err(format!("the transfer failed: {reason}"))),
                _ => None,
            }
        }
        _ => None,
    })??;
    check(received.is_available(), "the received file is not available")?;
    let readable = to.ports.local_files.readable(&received).map_err(text)?;
    println!("      received as {:?} (encrypted: {}), readable at {}", received.local_path, received.encryption.is_some(), readable.display());
    check(std::fs::read(&readable).map_err(text)? == expected, "the received bytes differ from the sent ones")?;
    let exported = to.data_dir.join(format!("exported-{}", received.name));
    to.ports.local_files.export(&received, &exported).map_err(text)?;
    check(std::fs::read(&exported).map_err(text)? == expected, "the exported bytes differ from the sent ones")?;
    // A destination that cannot be written is named as such; the stored file is not blamed.
    for odd in [to.data_dir.join("no-such-folder/copy.bin"), to.data_dir.clone()] {
        let refused = to.ports.local_files.export(&received, &odd).expect_err("an unwritable destination must be refused").to_string();
        println!("      export to {}: {refused}", odd.display());
        check(refused.starts_with("Cannot write to") && refused.contains(&odd.display().to_string()), &format!("the error blames the wrong thing: {refused}"))?;
    }
    // The sender learns that the upload finished.
    from.wait(mark_from, TRANSFER, "upload complete", |event| match event {
        DomainEvent::MessageChanged { message, .. } if message.id == sent[0].id => {
            message.file.as_ref().filter(|file| file.state == TransferState::Complete).map(|_| ())
        }
        _ => None,
    })?;
    Ok(())
}

#[test]
#[ignore = "needs the chat core, the network and a scratch folder in CAUTE_E2E_DIR"]
fn two_profiles_talk_through_the_ports() {
    let (root, core_lib) = environment();
    assert_fresh(&root.join("alice"));
    assert_fresh(&root.join("bob"));
    std::fs::create_dir_all(&root).expect("the scratch folder");

    let mut report = Report::default();
    // Alice keeps files plain, Bob encrypted: both ways of storing are used.
    // Alice also gets the classic app's network settings (private routing on),
    // Bob the core's own defaults.
    let mut alice = Peer::new("alice", &root, &core_lib, false, Some(NetworkConfig::classic_defaults()));
    let mut bob = Peer::new("bob", &root, &core_lib, true, None);

    report.step("open two fresh databases without allowing an upgrade", || {
        for peer in [&alice, &bob] {
            let outcome = peer.ports.session.open("", false).map_err(text)?;
            check(outcome == OpenOutcome::Opened, &format!("{}: {outcome:?}", peer.name))?;
        }
        let version = alice.ports.session.version().map_err(text)?;
        println!("      core version {version}");
        Ok(())
    });

    report.step("create a profile on each side", || {
        for peer in [&mut alice, &mut bob] {
            check(peer.ports.profiles.list().map_err(text)?.is_empty(), "a fresh database already has a profile")?;
            let created = peer.ports.profiles.create(peer.name, "").map_err(text)?;
            check(created.active && created.display_name == peer.name, "the created profile is not the active one")?;
            let listed = peer.ports.profiles.list().map_err(text)?;
            check(listed.len() == 1 && listed[0] == created, "the profile list does not show the new profile")?;
            peer.profile = created.id;
        }
        Ok(())
    });

    report.step("load the chat lists and start both cores", || {
        for peer in [&mut alice, &mut bob] {
            let chats = peer.ports.chats.chats(peer.profile).map_err(text)?;
            println!("      {} starts with {} chat(s): {:?}", peer.name, chats.len(), chats.iter().map(|c| c.title.as_str()).collect::<Vec<_>>());
            check(chats.iter().any(|chat| chat.kind == ChatKind::Notes), "no notes folder")?;
            peer.ports.chats.tags(peer.profile).map_err(text)?;
            peer.start_pump();
            peer.ports.session.start().map_err(text)?;
        }
        Ok(())
    });

    let link = report.step("alice creates a one-time invitation", || {
        let mark = alice.mark();
        let pending = alice.ports.connections.invite(alice.profile, false).map_err(text)?;
        let link = pending.link.clone().ok_or("the invitation has no link")?;
        println!("      {link}");
        check(pending.initiated && !pending.incognito, "wrong invitation state")?;
        alice.wait(mark, MESSAGE, "the invitation in the chat list", |event| match event {
            DomainEvent::ChatChanged(chat) if chat.chat == ChatRef::Connection(pending.id) => Some(()),
            _ => None,
        })?;
        Ok(link)
    });

    let marks = (alice.mark(), bob.mark());
    report.step("bob checks the link and connects with it", || {
        let link = need(&link, "the invitation link")?;
        let plan = bob.ports.connections.plan(bob.profile, &link).map_err(text)?.plan;
        check(matches!(plan, LinkPlan::NewContact { .. }), &format!("unexpected plan {plan:?}"))?;
        check(alice.ports.connections.plan(alice.profile, &link).map_err(text)?.plan == LinkPlan::Own, "alice's own link is not recognised")?;
        let invalid = bob.ports.connections.plan(bob.profile, "https://example.com/not-a-link").map_err(text)?.plan;
        check(matches!(invalid, LinkPlan::Invalid(_)), &format!("a wrong link gave {invalid:?}"))?;
        let chat = bob.ports.connections.connect(bob.profile, &link, false).map_err(text)?;
        check(matches!(chat, Some(ChatRef::Connection(_))), &format!("connect returned {chat:?}"))
    });

    let contacts = report.step("both sides see the contact become ready", || {
        let bob_at_alice = alice.wait(marks.0, CONNECT, "contact ready", direct_ready)?;
        let alice_at_bob = bob.wait(marks.1, CONNECT, "contact ready", direct_ready)?;
        // The pending connection gave way to the contact on both sides.
        for (peer, mark, contact) in [(&alice, marks.0, bob_at_alice), (&bob, marks.1, alice_at_bob)] {
            peer.wait(mark, MESSAGE, "the connection replaced by the contact", |event| match event {
                DomainEvent::ChatRemoved { chat: ChatRef::Connection(_), replaced_by } if *replaced_by == Some(ChatRef::Direct(contact)) => Some(()),
                _ => None,
            })?;
        }
        Ok((ChatRef::Direct(bob_at_alice), ChatRef::Direct(alice_at_bob)))
    });
    let (to_bob, to_alice) = contacts.unzip();
    // Let the connection events settle before talking.
    std::thread::sleep(Duration::from_secs(2));

    let first = report.step("alice sends a text, bob receives it, alice sees it delivered", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        let (mark_a, mark_b) = (alice.mark(), bob.mark());
        let sent = alice.ports.messaging.send(to_bob, outgoing("hello *bob*")).map_err(text)?;
        check(sent.len() == 1 && sent[0].sender == Sender::Me && sent[0].can_edit(), "the sent message is not as expected")?;
        let received = bob.wait_message(mark_b, to_alice, "the text", |m| m.text.to_plain() == "hello bob")?;
        check(received.sender == Sender::Contact && received.is_unread(), "the received message is not unread from the contact")?;
        alice.wait_message(mark_a, to_bob, "delivery receipt", |m| m.id == sent[0].id && m.delivery == Delivery::Delivered)?;
        Ok((sent[0].id, received.id))
    });

    report.step("bob replies quoting it, alice receives the quote", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        let (_, at_bob) = need(&first, "the first message")?;
        let mark = alice.mark();
        let reply = Outgoing { text: "hi alice".into(), reply_to: Some(at_bob), ..Outgoing::default() };
        let sent = bob.ports.messaging.send(to_alice, reply).map_err(text)?;
        check(sent[0].quote.as_ref().is_some_and(|quote| quote.text == "hello *bob*"), "bob's reply has no quote")?;
        let received = alice.wait_message(mark, to_bob, "the reply", |m| m.text.to_plain() == "hi alice")?;
        let quote = received.quote.ok_or("the received reply has no quote")?;
        check(quote.message == first.map(|(at_alice, _)| at_alice), "the quote does not point at alice's message")
    });

    report.step("alice edits her message, bob sees the new text", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        let (at_alice, at_bob) = need(&first, "the first message")?;
        let mark = bob.mark();
        let edited = alice.ports.messaging.edit(to_bob, at_alice, "hello bob, edited").map_err(text)?;
        check(edited.edited && edited.text.to_plain() == "hello bob, edited", "the edit is not in the returned message")?;
        bob.wait_message(mark, to_alice, "the edit", |m| m.id == at_bob && m.edited && m.text.to_plain() == "hello bob, edited")?;
        let details = alice.ports.chats.details(to_bob, at_alice).map_err(text)?;
        check(details.versions.len() == 2, &format!("expected two versions, got {}", details.versions.len()))
    });

    report.step("bob reacts, alice sees the reaction", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        let (at_alice, at_bob) = need(&first, "the first message")?;
        let mark = alice.mark();
        let thumb = Reaction("👍".into());
        let reacted = bob.ports.messaging.react(to_alice, at_bob, &thumb, true).map_err(text)?;
        check(reacted.reactions.iter().any(|r| r.reaction == thumb && r.mine), "bob's reaction is not on his copy")?;
        alice.wait_message(mark, to_bob, "the reaction", |m| {
            m.id == at_alice && m.reactions.iter().any(|r| r.reaction == thumb && r.count == 1 && !r.mine)
        })?;
        Ok(())
    });

    report.step("alice deletes a message for everyone, bob sees it go", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        let mark = bob.mark();
        let sent = alice.ports.messaging.send(to_bob, outgoing("this will be deleted")).map_err(text)?;
        let received = bob.wait_message(mark, to_alice, "the message to delete", |m| m.text.to_plain() == "this will be deleted")?;
        check(sent[0].delete_modes().contains(&DeleteMode::ForEveryone), "the message cannot be deleted for everyone")?;
        let mark = bob.mark();
        let kept = alice.ports.messaging.delete(to_bob, &[sent[0].id], DeleteMode::ForEveryone).map_err(text)?;
        println!("      alice keeps {} marked message(s)", kept.len());
        bob.wait(mark, MESSAGE, "the deletion", |event| match event {
            DomainEvent::MessageChanged { message, .. } if message.id == received.id && message.deletion.is_some() => Some(()),
            DomainEvent::MessagesRemoved { ids, .. } if ids.contains(&received.id) => Some(()),
            _ => None,
        })?;
        // The row that follows a deletion is read from the database: it must
        // keep the unread counter (bob has not read anything yet).
        let row = bob.wait(mark, MESSAGE, "the chat row after the deletion", |event| match event {
            DomainEvent::ChatChanged(row) if row.chat == to_alice => Some(row.clone()),
            _ => None,
        })?;
        check(row.stats.unread >= 2 && row.last.is_some(), &format!("the refreshed row lost its counters: {:?}", row.stats))
    });

    report.step("bob reads the chat: history, search and counters agree", || {
        let to_alice = need(&to_alice, "the contact")?;
        let page = bob.ports.chats.messages(to_alice, Page::Latest { count: 50 }).map_err(text)?;
        let texts: Vec<String> = page.iter().filter(|m| m.is_message()).map(|m| m.text.to_plain()).collect();
        println!("      bob's history: {texts:?}");
        check(texts.iter().any(|t| t == "hello bob, edited") && texts.iter().any(|t| t == "hi alice"), "the history misses messages")?;
        check(page.windows(2).all(|pair| pair[0].id < pair[1].id), "the page is not oldest first")?;
        let found = bob.ports.chats.search(to_alice, "edited", 10).map_err(text)?;
        check(found.len() == 1 && found[0].text.to_plain() == "hello bob, edited", "search did not find the edited message")?;
        let before = bob.ports.chats.messages(to_alice, Page::Before { id: page[page.len() - 1].id, count: 2 }).map_err(text)?;
        check(before.len() == 2 && before[1].id < page[page.len() - 1].id, "paging backwards is wrong")?;
        let row = |peer: &Peer| -> Result<Chat, String> {
            let chats = peer.ports.chats.chats(peer.profile).map_err(text)?;
            chats.into_iter().find(|chat| chat.chat == to_alice).ok_or_else(|| "the contact is not in the chat list".to_owned())
        };
        let unread = row(&bob)?;
        check(unread.stats.unread > 0 && unread.can_send(), "the chat should have unread messages and allow sending")?;
        bob.ports.chats.mark_read(to_alice).map_err(text)?;
        check(row(&bob)?.stats.unread == 0, "marking read left unread messages")?;
        bob.ports.chats.set_favorite(to_alice, true).map_err(text)?;
        check(row(&bob)?.favorite, "the favourite mark was not stored")
    });

    let small = root.join("small.bin");
    let big = root.join("big.bin");
    let back = root.join("back.txt");
    std::fs::write(&small, noise(5_000, 1)).expect("the scratch folder is writable");
    std::fs::write(&big, noise(1_500_000, 2)).expect("the scratch folder is writable");
    std::fs::write(&back, noise(20_000, 3)).expect("the scratch folder is writable");

    report.step("a small file (5 kB) from alice to bob, stored encrypted by bob", || {
        transfer(&alice, &bob, need(&to_bob, "the contact")?, need(&to_alice, "the contact")?, &small, "small file")
    });
    report.step("a large file (1.5 MB, XFTP) from alice to bob", || {
        let mark = bob.mark();
        transfer(&alice, &bob, need(&to_bob, "the contact")?, need(&to_alice, "the contact")?, &big, "large file")?;
        let progress = bob.events.lock().unwrap()[mark..].iter().filter(|e| matches!(e, DomainEvent::FileProgress { .. })).count();
        println!("      bob saw {progress} progress event(s)");
        Ok(())
    });
    report.step("a file (20 kB) from bob to alice, encrypted locally by bob before sending", || {
        transfer(&bob, &alice, need(&to_alice, "the contact")?, need(&to_bob, "the contact")?, &back, "file back")
    });

    report.step("alice sends a picture: bob gets an image with a preview, and it downloads without being asked", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        // Noise compresses badly: the picture has to be scaled to fit what peers receive unasked.
        let photo = root.join("holiday photo.png");
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let noisy = image::RgbImage::from_fn(1200, 800, |_, _| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            image::Rgb([(seed >> 8) as u8, (seed >> 24) as u8, (seed >> 40) as u8])
        });
        noisy.save(&photo).map_err(text)?;
        let original = std::fs::read(&photo).map_err(text)?;
        let preview = alice.ports.local_files.thumbnail(&photo).map_err(text)?;
        check(preview.starts_with("data:image/jpg;base64,") && preview.len() <= 14_000, &format!("the preview is not a small jpg data URI ({} chars)", preview.len()))?;
        check(alice.ports.local_files.thumbnail(&small).is_err(), "a file that is not a picture has no preview")?;

        let mark = bob.mark();
        let message = Outgoing { text: "look".into(), attachment: Some(Attachment { path: photo.clone(), kind: AttachmentKind::Image }), ..Outgoing::default() };
        let sent = alice.ports.messaging.send(to_bob, message).map_err(text)?;
        let sent_file = sent.first().and_then(|m| m.file.clone()).ok_or("the sent message has no file")?;
        println!("      sent as {:?}: {} bytes (the original has {})", sent_file.name, sent_file.size, original.len());
        check(matches!(&sent[0].content, Content::Image { preview } if preview.starts_with("data:image/jpg;base64,") && preview.len() <= 14_000), &format!("not sent as an image: {:?}", sent[0].content))?;
        check(sent_file.name.starts_with("IMG_") && sent_file.name.ends_with(".jpg"), "the picture went out under its own file name")?;
        check(sent_file.size <= 261_120, "the picture was not scaled to the size peers receive without asking")?;
        check(std::fs::read(&photo).map_err(text)? == original, "the original picture was changed")?;

        let received = bob.wait_message(mark, to_alice, "the image message", |m| m.text.to_plain() == "look" && matches!(m.content, Content::Image { .. }))?;
        check(matches!(&received.content, Content::Image { preview } if preview.starts_with("data:image/jpg;base64,")), "the received image has no preview")?;
        // Nobody calls `receive`: the gateway asks for small pictures itself.
        let file = bob.wait(mark, TRANSFER, "the picture downloaded without asking", |event| match event {
            DomainEvent::MessageChanged { message, .. } if message.id == received.id => {
                message.file.clone().filter(|file| file.state == TransferState::Complete)
            }
            _ => None,
        })?;
        let readable = bob.ports.local_files.readable(&file).map_err(text)?;
        let picture = image::open(&readable).map_err(text)?;
        println!("      bob has it as {:?}, {}x{}", file.local_path, picture.width(), picture.height());
        check(picture.width() <= 1200 && picture.width() * 2 == picture.height() * 3, "the received picture lost its shape")
    });

    report.step("a message that arrives after a later one keeps the core's order, and paging neither repeats nor skips", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        // Bob goes offline, alice writes, bob comes back and writes before alice's message reaches him.
        bob.ports.control.stop_chat().map_err(text)?;
        alice.ports.messaging.send(to_bob, outgoing("sent while bob was away")).map_err(text)?;
        std::thread::sleep(Duration::from_secs(3));
        let mark = bob.mark();
        bob.ports.session.start().map_err(text)?;
        let own = bob.ports.messaging.send(to_alice, outgoing("written before it arrived")).map_err(text)?;
        let late = bob.wait_message(mark, to_alice, "the late message", |m| m.text.to_plain() == "sent while bob was away")?;
        println!("      own #{} sent {} / late #{} sent {}", own[0].id, own[0].sent_at.0, late.id, late.sent_at.0);
        check(late.sent_at < own[0].sent_at && late.id > own[0].id, "the messages did not cross; the order was not put to the test")?;
        check(own[0].order_key() < late.order_key(), "the late message does not stand after the one written before it arrived")?;

        // What the core lists, in its order.
        let all = bob.ports.chats.messages(to_alice, Page::Latest { count: 500 }).map_err(text)?;
        let position = |id| all.iter().position(|m: &Message| m.id == id);
        check(position(own[0].id) < position(late.id), "the core's own order is different from the order key")?;
        check(all.windows(2).all(|pair| pair[0].order_key() < pair[1].order_key()), "a page is not in the order of its keys")?;

        // Paging as the application does it: two at a time, anchored on the first loaded message.
        let mut loaded = bob.ports.chats.messages(to_alice, Page::Latest { count: 2 }).map_err(text)?;
        let mut requests = 0;
        loop {
            let anchor = loaded.first().ok_or("an empty chat")?.id;
            let page = bob.ports.chats.messages(to_alice, Page::Before { id: anchor, count: 2 }).map_err(text)?;
            requests += 1;
            if page.is_empty() {
                break;
            }
            check(page.iter().all(|m| loaded.iter().all(|known| known.id != m.id)), "a page brought messages that were loaded already")?;
            // Merged as the state merges: by the order key.
            for message in page {
                let index = loaded.partition_point(|m| m.order_key() <= message.order_key());
                loaded.insert(index, message);
            }
            check(requests < 200, "paging does not end")?;
        }
        let ids = |list: &[Message]| list.iter().map(|m| m.id.0).collect::<Vec<_>>();
        println!("      {} messages in {requests} page(s)", loaded.len());
        check(ids(&loaded) == ids(&all), &format!("paged {:?}, the core has {:?}", ids(&loaded), ids(&all)))
    });

    report.step("contact preferences: a disappearing-messages timer and a refused feature, seen by both", || {
        let (to_bob, to_alice) = (need(&to_bob, "the contact")?, need(&to_alice, "the contact")?);
        let (ChatRef::Direct(bob_contact), ChatRef::Direct(alice_contact)) = (to_bob, to_alice) else { return Err("not contacts".into()) };
        let before = alice.ports.chat_preferences.contact(bob_contact).map_err(text)?;
        check(before.features.len() == ContactFeature::ALL.len() && before.timer.is_none(), &format!("unexpected preferences {before:?}"))?;
        check(before.features.iter().all(|state| state.mine.is_none()), "nothing was overridden yet")?;
        let mark = bob.mark();
        let update = ContactPreferencesUpdate { allow: vec![(ContactFeature::Voice, Some(Allow::No))], timer: Some(Some(3600)) };
        let after = alice.ports.chat_preferences.set_contact(bob_contact, &update).map_err(text)?;
        check(after.disappearing_after() == Some(3600), &format!("the timer is not in effect: {after:?}"))?;
        let voice = after.get(ContactFeature::Voice).ok_or("no voice preference")?;
        check(voice.mine == Some(Allow::No) && !voice.enabled_for_me && voice.my_default == Allow::Yes, &format!("voice: {voice:?}"))?;
        // Bob is told and sees alice's side.
        bob.wait(mark, MESSAGE, "the contact's preferences", |event| match event {
            DomainEvent::ChatChanged(row) if row.chat == to_alice => Some(()),
            DomainEvent::MessagesAdded { chat, .. } if *chat == to_alice => Some(()),
            _ => None,
        })?;
        let deadline = Instant::now() + MESSAGE;
        loop {
            let at_bob = bob.ports.chat_preferences.contact(alice_contact).map_err(text)?;
            let voice = at_bob.get(ContactFeature::Voice).ok_or("no voice preference")?;
            if voice.theirs == Allow::No && !voice.enabled_for_me {
                break;
            }
            check(Instant::now() < deadline, &format!("bob does not see the change: {voice:?}"))?;
            std::thread::sleep(Duration::from_millis(500));
        }
        // A message sent now carries the timer.
        let mark = bob.mark();
        let timed = alice.ports.messaging.send(to_bob, outgoing("this will disappear")).map_err(text)?;
        check(timed[0].disappears_after == Some(3600), &format!("the message has no timer: {:?}", timed[0].disappears_after))?;
        let received = bob.wait_message(mark, to_alice, "the timed message", |m| m.text.to_plain() == "this will disappear")?;
        check(received.disappears_after == Some(3600), "the received message has no timer")?;
        // Back to the profile's choices.
        let reset = ContactPreferencesUpdate { allow: vec![(ContactFeature::Voice, None)], timer: Some(None) };
        let after = alice.ports.chat_preferences.set_contact(bob_contact, &reset).map_err(text)?;
        check(after.disappearing_after().is_none() && after.get(ContactFeature::Voice).is_some_and(|v| v.mine.is_none() && v.enabled_for_me), &format!("not reset: {after:?}"))
    });

    report.step("a chat's message lifetime: its own, never, and the profile's again", || {
        let to_bob = need(&to_bob, "the contact")?;
        check(alice.ports.lifetimes.profile(alice.profile).map_err(text)?.is_none(), "a fresh profile keeps messages")?;
        check(alice.ports.lifetimes.chat(to_bob).map_err(text)? == ChatLifetime::FollowProfile, "a fresh chat follows the profile")?;
        for lifetime in [ChatLifetime::After(86_400), ChatLifetime::Never, ChatLifetime::FollowProfile] {
            alice.ports.lifetimes.set_chat(alice.profile, to_bob, lifetime).map_err(text)?;
            let stored = alice.ports.lifetimes.chat(to_bob).map_err(text)?;
            check(stored == lifetime, &format!("set {lifetime:?}, read {stored:?}"))?;
        }
        Ok(())
    });

    let group_at_alice = report.step("alice creates a group and invites bob", || {
        let to_bob = need(&to_bob, "the contact")?;
        let ChatRef::Direct(bob_contact) = to_bob else { return Err("not a contact".into()) };
        let details = GroupDetails { display_name: "team".into(), welcome: "welcome to the team".into(), ..GroupDetails::default() };
        let group = alice.ports.groups.create(alice.profile, &details, false).map_err(text)?;
        let ChatRef::Group(group_id) = group else { return Err(format!("create returned {group:?}")) };
        let stored = alice.ports.groups.details(group_id).map_err(text)?;
        check(stored.display_name == "team" && stored.welcome == "welcome to the team", "the group details were not stored")?;
        alice.ports.groups.add_member(group_id, bob_contact, Role::Member).map_err(text)?;
        Ok(group_id)
    });

    let group_at_bob = report.step("bob receives the invitation and joins", || {
        need(&group_at_alice, "the group")?;
        let invited = bob.wait(0, CONNECT, "group invitation", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Group(group), kind: ChatKind::Group { member: false, .. }, .. }) => Some(*group),
            _ => None,
        })?;
        let mark = bob.mark();
        bob.ports.groups.join(invited).map_err(text)?;
        bob.wait(mark, CONNECT, "membership", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Group(group), kind: ChatKind::Group { member: true, my_role: Role::Member, .. }, .. })
                if *group == invited =>
            {
                Some(())
            }
            _ => None,
        })?;
        Ok(invited)
    });

    report.step("alice sees bob as an active member", || {
        let group = need(&group_at_alice, "the group")?;
        need(&group_at_bob, "bob's membership")?;
        let deadline = Instant::now() + CONNECT;
        loop {
            let members = alice.ports.groups.members(group).map_err(text)?;
            if members.iter().any(|member| member.display_name == "bob" && member.status == MemberStatus::Active) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("bob is not active: {members:?}"));
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });

    report.step("a message each way in the group", || {
        let (at_alice, at_bob) = (ChatRef::Group(need(&group_at_alice, "the group")?), ChatRef::Group(need(&group_at_bob, "the group")?));
        let mark = bob.mark();
        alice.ports.messaging.send(at_alice, outgoing("hello team")).map_err(text)?;
        let received = bob.wait_message(mark, at_bob, "the group message", |m| m.text.to_plain() == "hello team")?;
        check(matches!(&received.sender, Sender::Member { name, role: Role::Owner, .. } if name == "alice"), "the sender is not alice the owner")?;
        let mark = alice.mark();
        bob.ports.messaging.send(at_bob, outgoing("hello from bob")).map_err(text)?;
        let received = alice.wait_message(mark, at_alice, "the group message", |m| m.text.to_plain() == "hello from bob")?;
        check(matches!(&received.sender, Sender::Member { name, role: Role::Member, .. } if name == "bob"), "the sender is not bob the member")
    });

    report.step("group preferences: the owner sets them, a member sees them and cannot set them", || {
        let (at_alice, at_bob) = (need(&group_at_alice, "the group")?, need(&group_at_bob, "the group")?);
        let before = alice.ports.chat_preferences.group(at_alice).map_err(text)?;
        check(before.features.len() == GroupFeature::ALL.len(), &format!("unexpected preferences {before:?}"))?;
        check(!before.allows(GroupFeature::DirectMessages, Role::Owner) && before.disappearing_after().is_none(), "the core's defaults changed")?;
        let wanted = GroupPreferences { timer: Some(86_400), ..GroupPreferences::default() }
            .with(GroupFeature::DirectMessages, true, None)
            .with(GroupFeature::TimedMessages, true, None)
            .with(GroupFeature::Voice, true, Some(Role::Admin));
        let after = alice.ports.chat_preferences.set_group(at_alice, &wanted).map_err(text)?;
        check(after.disappearing_after() == Some(86_400) && after.allows(GroupFeature::DirectMessages, Role::Member), &format!("not set: {after:?}"))?;
        check(after.allows(GroupFeature::Voice, Role::Admin) && !after.allows(GroupFeature::Voice, Role::Member), "the role limit was not set")?;
        check(after.allows(GroupFeature::Reactions, Role::Member), "a feature that was not mentioned changed")?;
        // The welcome message and the name survive a change of preferences.
        let details = alice.ports.groups.details(at_alice).map_err(text)?;
        check(details.display_name == "team" && details.welcome == "welcome to the team", &format!("the profile was damaged: {details:?}"))?;
        let deadline = Instant::now() + MESSAGE;
        loop {
            let seen = bob.ports.chat_preferences.group(at_bob).map_err(text)?;
            if seen == after {
                break;
            }
            check(Instant::now() < deadline, &format!("bob sees {seen:?}"))?;
            std::thread::sleep(Duration::from_millis(500));
        }
        check(bob.ports.chat_preferences.set_group(at_bob, &wanted.clone().with(GroupFeature::Voice, false, None)).is_err(), "a member changed the group's preferences")?;
        // Disappearing messages off again, so the rest of the history stays.
        let off = GroupPreferences::default().with(GroupFeature::TimedMessages, false, None);
        check(alice.ports.chat_preferences.set_group(at_alice, &off).map_err(text)?.disappearing_after().is_none(), "the timer is still on")
    });

    report.step("who reacted, and a member: details, blocked for me, security code", || {
        let (at_alice, at_bob) = (need(&group_at_alice, "the group")?, need(&group_at_bob, "the group")?);
        let (mark_a, mark_b) = (alice.mark(), bob.mark());
        let sent = alice.ports.messaging.send(ChatRef::Group(at_alice), outgoing("who likes this?")).map_err(text)?;
        let at_bobs = bob.wait_message(mark_b, ChatRef::Group(at_bob), "the message", |m| m.text.to_plain() == "who likes this?")?;
        let thumb = Reaction("👍".into());
        bob.ports.messaging.react(ChatRef::Group(at_bob), at_bobs.id, &thumb, true).map_err(text)?;
        alice.wait_message(mark_a, ChatRef::Group(at_alice), "the reaction", |m| m.id == sent[0].id && !m.reactions.is_empty())?;
        let reactors = alice.ports.reactions.reactors(at_alice, sent[0].id, &thumb).map_err(text)?;
        check(reactors.len() == 1 && reactors[0].name == "bob" && !reactors[0].at.0.is_empty(), &format!("reactors: {reactors:?}"))?;
        check(alice.ports.reactions.reactors(at_alice, sent[0].id, &Reaction("🚀".into())).map_err(text)?.is_empty(), "nobody sent a rocket")?;

        let member = alice.ports.groups.members(at_alice).map_err(text)?.into_iter().find(|m| m.display_name == "bob").ok_or("bob is not a member")?;
        let info = alice.ports.members.info(at_alice, member.id).map_err(text)?;
        println!("      member facts: {:?}", info.facts);
        check(info.member.id == member.id && info.contact == Some(ContactId(match need(&to_bob, "the contact")? { ChatRef::Direct(c) => c.0, _ => 0 })), &format!("member info: {info:?}"))?;
        check(!info.facts.is_empty() && !info.verified, "a fresh member is not verified and has connection facts")?;
        alice.ports.members.block_for_me(at_alice, member.id, true).map_err(text)?;
        let blocked = alice.ports.groups.members(at_alice).map_err(text)?.into_iter().find(|m| m.id == member.id).ok_or("gone")?;
        check(blocked.blocked_by_me && !blocked.blocked_for_all, "the member is not blocked for me only")?;
        alice.ports.members.block_for_me(at_alice, member.id, false).map_err(text)?;
        check(!alice.ports.members.info(at_alice, member.id).map_err(text)?.member.blocked_by_me, "the member is still blocked")?;
        let code = alice.ports.members.security_code(at_alice, member.id).map_err(text)?;
        check(code.split_whitespace().count() > 3, &format!("an odd security code: {code}"))?;
        check(!alice.ports.members.verify(at_alice, member.id, Some("12345")).map_err(text)?, "a wrong code was accepted")?;
        check(alice.ports.members.verify(at_alice, member.id, Some(&code)).map_err(text)?, "the right code was refused")?;
        check(alice.ports.members.info(at_alice, member.id).map_err(text)?.verified, "the member is not marked verified")?;
        check(!alice.ports.members.verify(at_alice, member.id, None).map_err(text)?, "the mark was not cleared")?;
        // The existing direct chat is the one offered for writing to this member.
        check(alice.ports.members.direct_chat(at_alice, member.id, "").map_err(text)? == need(&to_bob, "the contact")?, "a second chat with bob was made")
    });

    report.step("notes, markdown, contact details, security code, address, tags", || {
        let to_bob = need(&to_bob, "the contact")?;
        let ChatRef::Direct(bob_contact) = to_bob else { return Err("not a contact".into()) };
        let ChatRef::Direct(alice_contact) = need(&to_alice, "the contact")? else { return Err("not a contact".into()) };
        let chats = alice.ports.chats.chats(alice.profile).map_err(text)?;
        let notes = chats.iter().find(|chat| chat.kind == ChatKind::Notes).ok_or("no notes")?.chat;
        let noted = alice.ports.messaging.send(notes, outgoing("a note to self")).map_err(text)?;
        check(noted.len() == 1 && noted[0].sender == Sender::Me, "the note was not stored")?;
        let parsed = alice.ports.markdown.parse("*bold* and https://simplex.chat");
        check(parsed.to_plain() == "bold and https://simplex.chat" && parsed.links().count() == 1, "markdown was not parsed")?;
        let details = alice.ports.contacts.details(bob_contact).map_err(text)?;
        check(details.display_name == "bob" && !details.facts.is_empty(), "contact details are empty")?;
        let code_a = alice.ports.contacts.security_code(bob_contact).map_err(text)?;
        let code_b = bob.ports.contacts.security_code(alice_contact).map_err(text)?;
        check(!code_a.is_empty() && code_a == code_b, "the security codes differ")?;
        check(alice.ports.contacts.verify(bob_contact, Some(&code_b)).map_err(text)?, "the right code was not accepted")?;
        check(alice.ports.contacts.details(bob_contact).map_err(text)?.verified, "the contact is not marked verified")?;
        alice.ports.contacts.set_alias(bob_contact, "Bobby").map_err(text)?;
        check(alice.ports.connections.address(alice.profile).map_err(text)?.is_none(), "a fresh profile has an address")?;
        let address = alice.ports.connections.create_address(alice.profile).map_err(text)?;
        check(alice.ports.connections.address(alice.profile).map_err(text)? == Some(address.clone()), "the address is not shown")?;
        check(alice.ports.connections.set_auto_accept(alice.profile, true).map_err(text)?.auto_accept, "auto-accept was not set")?;
        let tags = alice.ports.chats.create_tag(Some("🙂"), "friends").map_err(text)?;
        alice.ports.chats.set_tags(to_bob, &[tags[0].id]).map_err(text)?;
        let row = alice.ports.chats.chats(alice.profile).map_err(text)?.into_iter().find(|chat| chat.chat == to_bob).ok_or("no row")?;
        check(row.title == "Bobby" && row.tags == [tags[0].id], &format!("alias or tag missing: {} {:?}", row.title, row.tags))?;
        // Lists are renamed and reordered.
        let two = alice.ports.chats.create_tag(None, "work").map_err(text)?;
        check(two.len() == 2, "the second list was not created")?;
        let renamed = alice.ports.tag_editor.update(two[0].id, None, "close friends").map_err(text)?;
        check(renamed[0].text == "close friends" && renamed[0].emoji.is_none() && renamed[1].text == "work", &format!("not renamed: {renamed:?}"))?;
        let reordered = alice.ports.tag_editor.reorder(&[two[1].id, two[0].id]).map_err(text)?;
        check(reordered.iter().map(|tag| tag.id).collect::<Vec<_>>() == [two[1].id, two[0].id], &format!("not reordered: {reordered:?}"))?;
        check(alice.ports.chats.tags(alice.profile).map_err(text)? == reordered, "the order is not kept")
    });

    let second = report.step("bob makes a second profile, which asks for contact through alice's address", || {
        let address = alice.ports.connections.address(alice.profile).map_err(text)?.ok_or("alice has no address")?;
        // Alice answers requests herself in this step.
        alice.ports.connections.set_auto_accept(alice.profile, false).map_err(text)?;
        let created = bob.ports.profiles.create("bob2", "Bob Two").map_err(text)?;
        let active = if created.active { created } else { bob.ports.profiles.switch(created.id, None).map_err(text)? };
        check(active.active && active.display_name == "bob2", "the second profile is not active")?;
        check(bob.ports.profiles.list().map_err(text)?.len() == 2, "bob should have two profiles")?;
        bob.ports.chats.chats(active.id).map_err(text)?;
        let plan = bob.ports.connections.plan(active.id, &address.link).map_err(text)?.plan;
        check(plan == LinkPlan::NewContact { name: Some("alice".into()) }, &format!("unexpected plan {plan:?}"))?;
        let (mark_a, mark_b) = (alice.mark(), bob.mark());
        bob.ports.connections.connect(active.id, &address.link, false).map_err(text)?;
        let request = alice.wait(mark_a, CONNECT, "contact request", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Request(request), kind: ChatKind::Request, title, .. }) if title == "bob2" => Some(*request),
            _ => None,
        })?;
        let mark_accept = alice.mark();
        alice.ports.connections.accept(request, false).map_err(text)?;
        let contact = alice.wait(mark_accept, CONNECT, "the request replaced by a contact", |event| match event {
            DomainEvent::ChatRemoved { chat: ChatRef::Request(r), replaced_by: Some(ChatRef::Direct(contact)) } if *r == request => Some(*contact),
            _ => None,
        })?;
        alice.wait(mark_accept, CONNECT, "the new contact ready", |event| direct_ready(event).filter(|c| *c == contact))?;
        let alice_at_bob2 = bob.wait(mark_b, CONNECT, "contact ready", direct_ready)?;
        let mark = alice.mark();
        bob.ports.messaging.send(ChatRef::Direct(alice_at_bob2), outgoing("hello from the second profile")).map_err(text)?;
        alice.wait_message(mark, ChatRef::Direct(contact), "the message", |m| m.text.to_plain() == "hello from the second profile")?;
        alice.ports.connections.delete_address(alice.profile).map_err(text)?;
        check(alice.ports.connections.address(alice.profile).map_err(text)?.is_none(), "the address was not deleted")?;
        Ok(active.id)
    });

    report.step("the second profile joins the group through its link", || {
        let second = need(&second, "the second profile")?;
        let group = need(&group_at_alice, "the group")?;
        let link = alice.ports.groups.create_link(group, Role::Member).map_err(text)?;
        check(alice.ports.groups.details(group).map_err(text)?.link.as_deref() == Some(link.as_str()), "the group link is not in the details")?;
        let with_role = alice.ports.group_links.link(group).map_err(text)?.ok_or("the link is not found")?;
        check(with_role.link == link && with_role.role == Role::Member, &format!("the link: {with_role:?}"))?;
        check(alice.ports.group_links.set_role(group, Role::Observer).map_err(text)?.role == Role::Observer, "the link's role was not changed")?;
        check(alice.ports.group_links.link(group).map_err(text)?.is_some_and(|l| l.role == Role::Observer), "the link's role is not kept")?;
        alice.ports.group_links.set_role(group, Role::Member).map_err(text)?;
        let plan = bob.ports.connections.plan(second, &link).map_err(text)?.plan;
        check(matches!(&plan, LinkPlan::NewGroup { name } if name.as_deref().is_none_or(|n| n == "team")), &format!("unexpected plan {plan:?}"))?;
        let mark = bob.mark();
        let started = bob.ports.connections.connect(second, &link, false).map_err(text)?;
        println!("      connect returned {started:?}");
        bob.wait(mark, CONNECT, "membership through the link", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Group(_), kind: ChatKind::Group { member: true, .. }, title, .. }) if title == "team" => Some(()),
            _ => None,
        })?;
        let deadline = Instant::now() + CONNECT;
        loop {
            let members = alice.ports.groups.members(group).map_err(text)?;
            if members.iter().filter(|member| member.status == MemberStatus::Active).count() == 2 {
                break;
            }
            if Instant::now() >= deadline {
                return Err(format!("the group does not have two active members: {members:?}"));
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        alice.ports.groups.delete_link(group).map_err(text)?;
        check(alice.ports.group_links.link(group).map_err(text)?.is_none(), "a deleted link is still reported")?;
        check(alice.ports.groups.details(group).map_err(text)?.link.is_none(), "the group link was not deleted")
    });

    report.step("alice writes directly to a member she has no chat with", || {
        let group = need(&group_at_alice, "the group")?;
        let second = need(&second, "the second profile")?;
        // The member who is also a contact: the chat that exists is the one offered.
        let members = alice.ports.groups.members(group).map_err(text)?;
        if let Some(known) = members.iter().find(|m| m.display_name == "bob2") {
            if let Some(contact) = alice.ports.members.info(group, known.id).map_err(text)?.contact {
                println!("      bob2 is the known contact {contact}");
                check(alice.ports.members.direct_chat(group, known.id, "").map_err(text)? == ChatRef::Direct(contact), "another chat was made for a known contact")?;
            }
        }
        // A profile that knows alice only from the group.
        let link = alice.ports.groups.create_link(group, Role::Member).map_err(text)?;
        let fourth = bob.ports.profiles.create("bob4", "").map_err(text)?;
        let fourth = if fourth.active { fourth } else { bob.ports.profiles.switch(fourth.id, None).map_err(text)? };
        bob.ports.chats.chats(fourth.id).map_err(text)?;
        let mark = bob.mark();
        bob.ports.connections.connect(fourth.id, &link, false).map_err(text)?;
        bob.wait(mark, CONNECT, "membership through the link", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Group(_), kind: ChatKind::Group { member: true, .. }, title, .. }) if title == "team" => Some(()),
            _ => None,
        })?;
        let deadline = Instant::now() + CONNECT;
        let member = loop {
            let members = alice.ports.groups.members(group).map_err(text)?;
            if let Some(member) = members.into_iter().find(|m| m.display_name == "bob4" && m.status == MemberStatus::Active) {
                break member;
            }
            check(Instant::now() < deadline, "bob4 did not become an active member")?;
            std::thread::sleep(Duration::from_secs(1));
        };
        check(alice.ports.members.info(group, member.id).map_err(text)?.contact.is_none(), "a member from the link is a contact already")?;
        let mark = bob.mark();
        let chat = alice.ports.members.direct_chat(group, member.id, "hello, directly").map_err(text)?;
        println!("      a new contact was made for the member: {chat:?}");
        check(matches!(chat, ChatRef::Direct(_)), "no direct chat was made")?;
        check(alice.ports.members.info(group, member.id).map_err(text)?.contact.map(ChatRef::Direct) == Some(chat), "the member does not point to the new chat")?;
        check(alice.ports.chats.chats(alice.profile).map_err(text)?.iter().any(|row| row.chat == chat && row.title == "bob4"), "the new chat is not in alice's list")?;
        bob.wait(mark, CONNECT, "the invitation to a direct chat, with its message", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Direct(_), last: Some(last), .. }) if last.text.to_plain() == "hello, directly" => Some(()),
            DomainEvent::MessagesAdded { chat: ChatRef::Direct(_), messages } if messages.iter().any(|m| m.text.to_plain() == "hello, directly") => Some(()),
            _ => None,
        })?;
        // Leave things as the next steps expect them.
        alice.ports.groups.delete_link(group).map_err(text)?;
        bob.ports.profiles.switch(second, None).map_err(text)?;
        bob.ports.profiles.delete(fourth.id, None).map_err(text)
    });

    report.step("a third profile looks at alice's address before connecting, then connects with a message alice can read", || {
        let second = need(&second, "the second profile")?;
        let address = alice.ports.connections.create_address(alice.profile).map_err(text)?;
        alice.ports.connections.set_auto_accept(alice.profile, false).map_err(text)?;
        let third = bob.ports.profiles.create("bob3", "").map_err(text)?;
        let third = if third.active { third } else { bob.ports.profiles.switch(third.id, None).map_err(text)? };
        bob.ports.chats.chats(third.id).map_err(text)?;

        let planned = bob.ports.connections.plan(third.id, &address.link).map_err(text)?;
        let preview = planned.preview.clone().ok_or(format!("the link shows nobody: {planned:?}"))?;
        check(planned.plan == LinkPlan::NewContact { name: Some("alice".into()) } && preview.name == "alice" && !preview.group, &format!("unexpected plan {planned:?}"))?;
        let mark_b = bob.mark();
        let prepared = bob.ports.prepared.prepare(third.id, &address.link).map_err(text)?;
        bob.wait(mark_b, MESSAGE, "the prepared chat", |event| match event {
            DomainEvent::ChatChanged(row) if row.chat == prepared && row.prepared && row.title == "alice" && !row.can_send() => Some(()),
            _ => None,
        })?;
        let listed = bob.ports.chats.chats(third.id).map_err(text)?.into_iter().find(|chat| chat.chat == prepared).ok_or("the prepared chat is not listed")?;
        check(listed.prepared, "the listed chat is not marked as prepared")?;
        // Alice has heard nothing so far.
        let mark_a = alice.mark();
        let connected = bob.ports.prepared.connect_prepared(prepared, false, Some("hi, this is bob3")).map_err(text)?;
        check(connected == prepared, "connecting made another chat")?;
        let request = alice.wait(mark_a, CONNECT, "contact request", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Request(request), kind: ChatKind::Request, title, .. }) if title == "bob3" => Some(*request),
            _ => None,
        })?;
        // The request can be read before it is answered.
        alice.ports.chats.chats(alice.profile).map_err(text)?;
        let first = alice.ports.chats.messages(ChatRef::Request(request), Page::Latest { count: 10 }).map_err(text)?;
        check(first.iter().any(|m| m.text.to_plain() == "hi, this is bob3" && m.sender == Sender::Contact), &format!("the request's message is not readable: {:?}", first.iter().map(|m| m.text.to_plain()).collect::<Vec<_>>()))?;
        let mark_accept = alice.mark();
        alice.ports.connections.accept(request, false).map_err(text)?;
        alice.wait(mark_accept, CONNECT, "the new contact ready", direct_ready)?;
        bob.wait(mark_b, CONNECT, "the prepared chat connected", |event| match event {
            DomainEvent::ChatChanged(row) if row.chat == prepared && !row.prepared && row.can_send() => Some(()),
            _ => None,
        })?;
        // Leave things as the next step expects them.
        alice.ports.connections.delete_address(alice.profile).map_err(text)?;
        bob.ports.profiles.switch(second, None).map_err(text)?;
        bob.ports.profiles.delete(third.id, None).map_err(text)
    });

    report.step("profiles: rename, mute, switch, hide, show, delete", || {
        let second = need(&second, "the second profile")?;
        let renamed = bob.ports.profiles.rename(second, "bob2", "Robert Two").map_err(text)?;
        check(renamed.full_name == "Robert Two" && renamed.title() == "bob2 (Robert Two)", "the profile was not renamed")?;
        check(!bob.ports.profiles.set_muted(second, true).map_err(text)?.notifications, "the profile was not muted")?;
        check(bob.ports.profiles.set_muted(second, false).map_err(text)?.notifications, "the profile was not unmuted")?;
        let first = bob.ports.profiles.switch(bob.profile, None).map_err(text)?;
        check(first.active && first.id == bob.profile, "switching back failed")?;
        let chats = bob.ports.chats.chats(bob.profile).map_err(text)?;
        check(chats.iter().any(|chat| chat.title == "alice"), "the first profile's chats are not back")?;
        check(bob.ports.profile_control.hide(second, "").is_err(), "hiding without a password must be refused")?;
        check(bob.ports.profile_control.hide(second, "secret").map_err(text)?.hidden, "the profile was not hidden")?;
        let listed = bob.ports.profiles.list().map_err(text)?;
        check(listed.iter().any(|profile| profile.id == second && profile.hidden), "the list does not show the profile as hidden")?;
        check(!bob.ports.profile_control.unhide(second, "secret").map_err(text)?.hidden, "the profile was not shown again")?;
        bob.ports.profiles.delete(second, None).map_err(text)?;
        let left = bob.ports.profiles.list().map_err(text)?;
        check(left.len() == 1 && left[0].id == bob.profile && left[0].active, &format!("profiles after deleting: {left:?}"))
    });

    report.step("stop both cores", || {
        for peer in [&mut alice, &mut bob] {
            peer.stop_pump();
            peer.ports.session.stop().map_err(text)?;
        }
        Ok(())
    });

    println!("\n=== {} step(s) passed, {} failed", report.passed.len(), report.failed.len());
    for (name, reason) in &report.failed {
        println!("FAILED {name}: {reason}");
    }
    assert!(report.failed.is_empty(), "{} step(s) failed", report.failed.len());
}

/// Opening an encrypted database: the passphrase is checked, a stopped
/// database can be opened again, and network settings the core refuses stop
/// the start instead of being skipped. Nothing here connects to a server.
#[test]
#[ignore = "needs the chat core and a scratch folder in CAUTE_E2E_DIR"]
fn passphrase_reopening_and_refused_network_settings() {
    let (root, core_lib) = environment();
    let data_dir = root.join("locked");
    assert_fresh(&data_dir);

    let first = CoreGateway::new(test_config(&data_dir, &core_lib)).ports();
    assert_eq!(first.session.open("correct horse", false).expect("open"), OpenOutcome::Opened);
    assert_eq!(first.session.open("anything", false).expect("open twice"), OpenOutcome::Opened, "an open session stays open");
    let created = first.profiles.create("carol", "Carol C").expect("create a profile");
    first.session.stop().expect("stop");
    assert!(first.profiles.list().is_err(), "a stopped session answers nothing");
    assert_eq!(first.events.next(Duration::from_millis(50)).expect("no events"), None);

    let mut config = test_config(&data_dir, &core_lib);
    // A proxy by host name: the core only takes IP addresses.
    config.network = Some(NetworkConfig { socks_proxy: Some("proxy.invalid".into()), ..NetworkConfig::classic_defaults() });
    let second = CoreGateway::new(config).ports();
    assert_eq!(second.session.open("wrong", false).expect("open"), OpenOutcome::WrongPassphrase);
    assert_eq!(second.session.open("", true).expect("open"), OpenOutcome::WrongPassphrase);
    assert_eq!(second.session.open("correct horse", false).expect("open"), OpenOutcome::Opened);
    let profiles = second.profiles.list().expect("profiles");
    assert_eq!(profiles, [created], "the profile survives closing and reopening");
    let refused = second.session.start().expect_err("settings the core refuses must stop the start");
    println!("start refused: {refused}");
    let chats = second.chats.chats(profiles[0].id).expect("the chat list is readable before the start");
    assert!(chats.iter().any(|chat| chat.kind == ChatKind::Notes));
    second.session.stop().expect("stop");
}

/// The application's use cases on a real core, with the platform ports of the
/// in-memory backend around it.
fn application(gateway: &Arc<CoreGateway>) -> (Arc<App>, FakeBackend) {
    let platform = FakeBackend::new();
    let core = gateway.ports();
    let mut ports = platform.ports();
    ports.session = core.session;
    ports.events = core.events;
    ports.profiles = core.profiles;
    ports.chats = core.chats;
    ports.messaging = core.messaging;
    ports.transfers = core.transfers;
    ports.local_files = core.local_files;
    ports.markdown = core.markdown;
    ports.connections = core.connections;
    ports.contacts = core.contacts;
    ports.groups = core.groups;
    ports.chat_preferences = core.chat_preferences;
    ports.lifetimes = core.lifetimes;
    ports.members = core.members;
    ports.reactions = core.reactions;
    ports.group_links = core.group_links;
    ports.tag_editor = core.tag_editor;
    ports.prepared = core.prepared;
    ports.network = core.network;
    ports.servers = core.servers;
    ports.database = core.database;
    ports.control = core.control;
    ports.privacy = core.privacy;
    ports.own_profile = core.own_profile;
    ports.console = core.console;
    ports.reports = core.reports;
    ports.opening = core.opening;
    ports.profile_control = core.profile_control;
    ports.reset = core.reset;
    (App::new(ports), platform)
}

/// Settings, the database and the life cycle of the core, driven through the
/// application's use cases on one real core. Only the server test and the
/// start of the chat touch the network.
#[test]
#[ignore = "needs the chat core and a scratch folder in CAUTE_E2E_DIR"]
fn settings_database_and_life_cycle_through_the_use_cases() {
    let (root, core_lib) = environment();
    let data_dir = root.join("settings");
    assert_fresh(&data_dir);
    std::fs::create_dir_all(&root).expect("the scratch folder");
    let mut config = test_config(&data_dir, &core_lib);
    config.network = Some(NetworkConfig::classic_defaults());
    let gateway = CoreGateway::new(config);
    let (app, platform) = application(&gateway);
    let phase = |app: &App| app.store().read(|state| state.phase.clone());
    let mut report = Report::default();

    report.step("a new data folder is recognised, and its database gets the passphrase the user chose", || {
        check(app.unlock().is_new_database(), "an empty folder was not taken for a new database")?;
        check(matches!(app.unlock().create(Some("two words")), Err(AppError::NotAllowed(_))), "a passphrase the classic app cannot open was accepted")?;
        check(app.unlock().is_new_database(), "a refused passphrase created a database")?;
        app.unlock().create(Some("first-pass")).map_err(text)?;
        check(phase(&app) == Phase::NoProfile, &format!("phase {:?}", phase(&app)))?;
        check(!app.unlock().is_new_database(), "the database is still taken for new")?;
        app.create_profile().execute("dora", "").map_err(text)?;
        app.unlock().resume().map_err(text)?;
        check(phase(&app) == Phase::Running && app.ports_for_tests().control.is_running().map_err(text)?, "the chat does not run")
    });
    let profile = app.store().read(|state| state.active_profile().map(|profile| profile.id)).unwrap_or(ProfileId(1));

    report.step("the console: raw commands, and a log only while recording", || {
        let console = &app.ports_for_tests().console;
        let version = console.send("/version").map_err(text)?;
        check(version.contains("versionInfo"), &format!("unexpected answer {version:.80}"))?;
        check(console.log(0).is_empty(), "something was recorded without being asked")?;
        app.console().record(true).map_err(text)?;
        check(platform.ports().preferences.get("developer.recordConsole").as_deref() == Some("true"), "recording is not remembered")?;
        let refusal = console.send("/_no such command").map_err(text)?;
        check(refusal.contains("\"error\""), "a refused command is not an answer")?;
        let log = console.log(0);
        check(log.len() == 2 && log[0].kind == ConsoleKind::Command && log[0].text == "/_no such command" && log[1].kind == ConsoleKind::Response, &format!("log: {log:?}"))
    });

    report.step("privacy: receipts, member contacts, encryption of local files", || {
        let before = app.ports_for_tests().privacy.settings(profile).map_err(text)?;
        check(before.receipts_contacts && before.receipts_groups && !before.auto_accept_member_contacts && before.encrypt_local_files && before.auto_receive_media, &format!("unexpected defaults {before:?}"))?;
        for change in [
            PrivacyChange::ReceiptsContacts { on: false, clear_overrides: true },
            PrivacyChange::ReceiptsGroups { on: false, clear_overrides: false },
            PrivacyChange::AutoAcceptMemberContacts(true),
            PrivacyChange::EncryptLocalFiles(false),
            PrivacyChange::AutoReceiveMedia(false),
        ] {
            app.change_privacy().execute(change).map_err(text)?;
        }
        let after = app.ports_for_tests().privacy.settings(profile).map_err(text)?;
        check(!after.receipts_contacts && !after.receipts_groups && after.auto_accept_member_contacts && !after.encrypt_local_files && !after.auto_receive_media, &format!("not changed: {after:?}"))?;
        check(platform.ports().preferences.get("privacy.encryptLocalFiles").as_deref() == Some("false"), "the device switch is not remembered")?;
        app.change_privacy().execute(PrivacyChange::EncryptLocalFiles(true)).map_err(text)?;
        app.change_privacy().execute(PrivacyChange::ReceiptsContacts { on: true, clear_overrides: false }).map_err(text)
    });

    report.step("the own profile: full name, description, picture, address in the profile", || {
        let picture = root.join("me.png");
        image::RgbImage::from_fn(300, 200, |x, y| image::Rgb([x as u8, y as u8, 120])).save(&picture).map_err(text)?;
        let avatar = app.ports_for_tests().own_profile.avatar(&picture).map_err(text)?;
        check(avatar.starts_with("data:image/jpg;base64,") && avatar.len() <= 12_500, "the profile picture is not a small jpg data URI")?;
        let mut own = app.ports_for_tests().own_profile.own(profile).map_err(text)?;
        check(own == OwnProfile { display_name: "dora".into(), ..OwnProfile::default() }, &format!("unexpected profile {own:?}"))?;
        own.full_name = "Dora D".into();
        own.bio = "explorer".into();
        own.image = Some(avatar.clone());
        let saved = app.update_own_profile().execute(&own).map_err(text)?;
        check(saved == own && app.ports_for_tests().own_profile.own(profile).map_err(text)? == own, &format!("not saved: {saved:?}"))?;
        check(app.store().read(|state| state.active_profile().map(|p| p.full_name.clone())) == Some("Dora D".into()), "the profile list did not follow")?;
        check(app.update_own_profile().share_address(true).is_err(), "an address that does not exist was put into the profile")?;
        let address = app.ports_for_tests().connections.create_address(profile).map_err(text)?;
        check(app.update_own_profile().share_address(true).map_err(text)?.address_in_profile, "the address is not in the profile")?;
        let with_short = app.ports_for_tests().own_profile.add_address_short_link(profile).map_err(text)?;
        check(with_short.link == address.link, &format!("the address changed: {} / {}", with_short.link, address.link))?;
        // The picture and the names survive, the address goes.
        let without = app.update_own_profile().share_address(false).map_err(text)?;
        check(!without.address_in_profile && without.image == Some(avatar) && without.bio == "explorer", &format!("the profile was damaged: {without:?}"))?;
        own.image = None;
        check(app.update_own_profile().execute(&own).map_err(text)?.image.is_none(), "the picture was not removed")
    });

    report.step("network settings: read, changed, and sent again at the next start", || {
        let mut settings = app.ports_for_tests().network.settings().map_err(text)?;
        check(settings.private_routing == PrivateRouting::Always && settings.socks_proxy.is_none(), &format!("not the classic defaults: {settings:?}"))?;
        settings.private_routing = PrivateRouting::Never;
        settings.ping_count = 5;
        settings.response_timeout.0 = Duration::from_secs(12);
        app.change_network().execute(&settings).map_err(text)?;
        check(app.ports_for_tests().network.settings().map_err(text)? == settings, "the core does not report what was applied")?;
        // Stopping and starting must not fall back to what the program started with.
        app.stop_chat().execute().map_err(text)?;
        app.start_chat().execute().map_err(text)?;
        check(app.ports_for_tests().network.settings().map_err(text)? == settings, "the settings were lost over a restart of the chat")?;
        let mut odd = settings.clone();
        odd.socks_proxy = Some("not a proxy".into());
        check(matches!(app.change_network().execute(&odd), Err(AppError::NotAllowed(_))), "an odd proxy was accepted")?;
        app.ports_for_tests().network.reconnect().map_err(text)
    });

    report.step("operators, conditions of use, servers and statistics", || {
        let servers = &app.ports_for_tests().servers;
        let operators = servers.operators().map_err(text)?;
        println!("      operators: {:?}", operators.iter().map(|o| (&o.name, o.enabled, &o.conditions)).collect::<Vec<_>>());
        check(operators.len() >= 2 && operators.iter().any(|operator| operator.name == "SimpleX Chat" && operator.enabled), "the preset operators are missing")?;
        let conditions = servers.conditions().map_err(text)?;
        check(conditions.id > 0 && conditions.text.contains("Conditions"), "no conditions of use")?;
        let ids: Vec<i64> = operators.iter().map(|operator| operator.id).collect();
        let accepted = servers.accept_conditions(conditions.id, &ids).map_err(text)?;
        check(accepted.iter().all(|operator| matches!(operator.conditions, ConditionsAcceptance::Accepted { .. })), &format!("not accepted: {accepted:?}"))?;
        let mut second = accepted[1].clone();
        second.enabled = !second.enabled;
        second.smp_proxy = !second.smp_proxy;
        let changed = servers.set_operators(std::slice::from_ref(&second)).map_err(text)?;
        check(changed[1].enabled == second.enabled && changed[1].smp_proxy == second.smp_proxy && changed[0] == accepted[0], &format!("operators after the change: {changed:?}"))?;
        servers.set_operators(&accepted).map_err(text)?;

        let listed = servers.servers(profile).map_err(text)?;
        let count = |kind| listed.iter().filter(|server| server.kind == kind).count();
        println!("      {} servers for messages, {} for files", count(ServerKind::Messages), count(ServerKind::Files));
        check(count(ServerKind::Messages) > 0 && count(ServerKind::Files) > 0 && listed.iter().all(|server| server.preset), "the preset servers are missing")?;
        check(servers.validate(profile, &listed).map_err(text)?.is_empty(), "the preset servers do not validate")?;
        let none: Vec<UserServer> = Vec::new();
        let problems = servers.validate(profile, &none).map_err(text)?;
        println!("      without any server: {problems:?}");
        check(!problems.is_empty(), "a list without servers validates")?;
        // An own server: a preset one's key under another host name.
        let preset = listed.iter().find(|server| server.kind == ServerKind::Messages).ok_or("no server")?;
        let key = preset.address.split('@').next().unwrap_or_default();
        let own = UserServer { id: None, kind: ServerKind::Messages, address: format!("{key}@smp.example.org"), preset: false, enabled: true, tested: None, operator: None };
        let mut wanted = listed.clone();
        wanted.push(own.clone());
        let saved = servers.set_servers(profile, &wanted).map_err(text)?;
        let stored = saved.iter().find(|server| server.address == own.address).ok_or("the own server was not saved")?;
        check(stored.id.is_some() && !stored.preset && stored.operator.is_none() && saved.len() == listed.len() + 1, &format!("saved as {stored:?}"))?;
        let removed = servers.set_servers(profile, &listed).map_err(text)?;
        check(removed.len() == listed.len() && removed.iter().all(|server| server.address != own.address), "the own server was not removed")?;

        let tested = servers.test(profile, &preset.address).map_err(text)?;
        println!("      test of {}: {}", preset.address.rsplit('@').next().unwrap_or_default(), tested.as_deref().unwrap_or("passed"));
        let unreachable = servers.test(profile, &format!("{key}@127.0.0.1:1")).map_err(text)?;
        println!("      test of an unreachable server: {unreachable:?}");
        check(unreachable.is_some(), "a server nobody runs passed the test")?;
        let statistics = app.ports_for_tests().network.statistics(profile).map_err(text)?;
        println!("      statistics since {}: {} server(s), {} subscription(s)", statistics.since.0, statistics.servers.len(), statistics.subscriptions_active);
        check(!statistics.since.0.is_empty(), "the statistics have no start")?;
        app.ports_for_tests().network.reset_statistics().map_err(text)
    });

    report.step("stop and start the chat; the stopped database stays readable", || {
        app.stop_chat().execute().map_err(text)?;
        check(phase(&app) == Phase::Stopped && !app.ports_for_tests().control.is_running().map_err(text)?, "the chat was not stopped")?;
        check(!app.ports_for_tests().chats.chats(profile).map_err(text)?.is_empty(), "a stopped database cannot be read")?;
        app.start_chat().execute().map_err(text)?;
        check(phase(&app) == Phase::Running && app.ports_for_tests().control.is_running().map_err(text)?, "the chat was not started again")
    });

    let archive = root.join("exported.zip");
    report.step("export an archive while the chat runs: it is stopped for it and runs again", || {
        let notes = app.store().read(|state| state.chats.iter().find(|chat| chat.kind == ChatKind::Notes).map(|chat| chat.chat)).ok_or("no notes")?;
        app.send_message().execute(notes, outgoing("kept in the archive")).map_err(text)?;
        let problems = app.export_archive().execute(&archive).map_err(text)?;
        let size = std::fs::metadata(&archive).map_err(text)?.len();
        println!("      {} bytes, problems: {problems:?}", size);
        check(problems.is_empty() && size > 10_000, "the archive is not complete")?;
        check(phase(&app) == Phase::Running && app.ports_for_tests().control.is_running().map_err(text)?, "the chat does not run after the export")?;
        let refused = app.export_archive().execute(&root.join("no-such-folder/a.zip")).expect_err("an unwritable archive path");
        println!("      export into a missing folder: {refused}");
        check(phase(&app) == Phase::Running, "a failed export left the chat stopped")
    });

    report.step("change the passphrase, refuse a wrong one, and find the database under the new one", || {
        let wrong = app.change_passphrase().execute("guess", "other-pass").expect_err("a wrong current passphrase");
        println!("      wrong current passphrase: {wrong}");
        check(matches!(wrong, AppError::NotAllowed(_)) && phase(&app) == Phase::Running && app.ports_for_tests().control.is_running().map_err(text)?, "a refused change did not leave the chat running")?;
        app.change_passphrase().execute("first-pass", "second-pass").map_err(text)?;
        check(phase(&app) == Phase::Running && app.ports_for_tests().control.is_running().map_err(text)?, "the chat does not run after the change")?;
        check(app.store().read(|state| state.chats.iter().any(|chat| chat.kind == ChatKind::Notes)), "the chat list is gone")?;
        let log = app.ports_for_tests().console.log(0);
        let recorded = log.iter().filter(|entry| entry.kind == ConsoleKind::Command && entry.text.starts_with("/_db encryption")).collect::<Vec<_>>();
        check(!recorded.is_empty() && recorded.iter().all(|entry| !entry.text.contains("pass")), "a passphrase reached the console log")?;
        // A second gateway on the same folder is the proof, once this one is closed.
        app.ports_for_tests().control.close().map_err(text)?;
        let other = CoreGateway::new(test_config(&data_dir, &core_lib)).ports();
        check(other.session.open("first-pass", false).map_err(text)? == OpenOutcome::WrongPassphrase, "the old passphrase still opens the database")?;
        check(other.session.open("second-pass", false).map_err(text)? == OpenOutcome::Opened, "the new passphrase does not open the database")?;
        other.session.stop().map_err(text)?;
        app.store().dispatch(&caute_application::events::DomainEvent::PhaseChanged(Phase::Locked));
        app.unlock().execute(Some("second-pass"), false).map_err(text)?;
        check(phase(&app) == Phase::Running, &format!("phase {:?}", phase(&app)))
    });

    report.step("remove the encryption, and delete the files", || {
        app.change_passphrase().execute("second-pass", "").map_err(text)?;
        check(phase(&app) == Phase::Running, "the chat does not run after removing the passphrase")?;
        let plain = app.change_passphrase().execute("second-pass", "third-pass").expect_err("the database is not encrypted any more");
        println!("      a passphrase for a database without one: {plain}");
        std::fs::write(data_dir.join("simplex_v1_files/leftover.bin"), noise(3000, 5)).map_err(text)?;
        let usage = app.ports_for_tests().database.files_usage().map_err(text)?;
        check(usage.files == 1 && usage.bytes == 3000, &format!("usage {usage:?}"))?;
        let freed = app.delete_files().execute().map_err(text)?;
        check(freed == usage && app.ports_for_tests().database.files_usage().map_err(text)?.files == 0, "the files were not deleted")?;
        check(phase(&app) == Phase::Running, "the chat does not run after deleting the files")
    });

    report.step("import the archive: the unlock screen follows, with the archive's passphrase", || {
        let problems = app.import_archive().execute(&archive).map_err(text)?;
        println!("      problems: {problems:?}");
        check(phase(&app) == Phase::Locked && app.store().read(|state| state.chats.is_empty()), "an import must end locked and empty")?;
        // The archive was made when the passphrase was "first-pass".
        app.unlock().execute(Some(""), false).map_err(text)?;
        check(phase(&app) == Phase::WrongPassphrase, &format!("phase {:?}", phase(&app)))?;
        app.unlock().execute(Some("first-pass"), false).map_err(text)?;
        check(phase(&app) == Phase::Running, &format!("phase {:?}", phase(&app)))?;
        let notes = app.store().read(|state| state.chats.iter().find(|chat| chat.kind == ChatKind::Notes).cloned()).ok_or("no notes after the import")?;
        check(notes.last.is_some_and(|last| last.text.to_plain() == "kept in the archive"), "the imported database is not the exported one")?;
        check(app.store().read(|state| state.active_profile().map(|p| p.display_name.clone())) == Some("dora".into()), "the profile is not back")
    });

    report.step("delete all chat data: nothing is left, and a new database is created", || {
        std::fs::write(data_dir.join("simplex_v1_files/kept-until-now.bin"), noise(2000, 9)).map_err(text)?;
        app.delete_all_data().execute().map_err(text)?;
        check(phase(&app) == Phase::Locked, &format!("phase {:?}", phase(&app)))?;
        check(app.store().read(|state| state.chats.is_empty() && state.profiles.is_empty()), "the state still shows chats")?;
        check(!app.ports_for_tests().database.exists() && app.unlock().is_new_database(), "a database is still there")?;
        let left: Vec<String> = std::fs::read_dir(&data_dir).map_err(text)?.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        println!("      left in the data folder: {left:?}");
        check(!left.iter().any(|name| name.ends_with(".db") || name.ends_with(".bak")), "database files are left")?;
        check(!data_dir.join("simplex_v1_files/kept-until-now.bin").exists(), "the files of the chat are left")?;
        check(!gateway.ports().control.is_running().map_err(text)?, "the core still runs")?;
        // The first start again: a new database, with a passphrase, and no profile.
        app.unlock().create(Some("fresh-pass")).map_err(text)?;
        check(phase(&app) == Phase::NoProfile, &format!("phase after creating: {:?}", phase(&app)))?;
        check(app.ports_for_tests().profiles.list().map_err(text)?.is_empty(), "the new database has a profile")?;
        app.create_profile().execute("erin", "").map_err(text)?;
        app.unlock().resume().map_err(text)?;
        check(phase(&app) == Phase::Running, &format!("phase after the first profile: {:?}", phase(&app)))?;
        check(app.store().read(|state| state.active_profile().map(|p| p.display_name.clone())) == Some("erin".into()), "the new profile is not active")?;
        check(app.store().read(|state| state.chats.iter().all(|chat| chat.title != "dora")), "something of the old data is back")
    });

    report.step("shut down", || {
        app.shutdown();
        check(!gateway.ports().control.is_running().map_err(text)?, "the core still runs")
    });

    println!("\n=== {} step(s) passed, {} failed", report.passed.len(), report.failed.len());
    for (name, reason) in &report.failed {
        println!("FAILED {name}: {reason}");
    }
    assert!(report.failed.is_empty(), "{} step(s) failed", report.failed.len());
}

// ---------------------------------------------------------------- later fixes

/// Opens a fresh database for a peer, creates its profile and starts the core.
fn started(name: &'static str, root: &Path, core_lib: &Path) -> Result<Peer, String> {
    assert_fresh(&root.join(name));
    let mut peer = Peer::new(name, root, core_lib, false, None);
    let outcome = peer.ports.session.open("", false).map_err(text)?;
    check(outcome == OpenOutcome::Opened, &format!("{name}: {outcome:?}"))?;
    peer.profile = peer.ports.profiles.create(name, "").map_err(text)?.id;
    peer.ports.chats.chats(peer.profile).map_err(text)?;
    peer.start_pump();
    peer.ports.session.start().map_err(text)?;
    Ok(peer)
}

/// Connects two started peers through a one-time invitation. Returns the
/// chat with the other side as each of them sees it.
fn befriend(inviter: &Peer, joiner: &Peer) -> Result<(ChatRef, ChatRef), String> {
    let marks = (inviter.mark(), joiner.mark());
    let link = inviter.ports.connections.invite(inviter.profile, false).map_err(text)?.link.ok_or("the invitation has no link")?;
    joiner.ports.connections.connect(joiner.profile, &link, false).map_err(text)?;
    let at_inviter = inviter.wait(marks.0, CONNECT, "contact ready", direct_ready)?;
    let at_joiner = joiner.wait(marks.1, CONNECT, "contact ready", direct_ready)?;
    std::thread::sleep(Duration::from_secs(2));
    Ok((ChatRef::Direct(at_inviter), ChatRef::Direct(at_joiner)))
}

/// Defects found after the first three tests were written, each checked on
/// the real core: contact cards, reports, event texts, opening at the first
/// unread message, typed mentions, group links with a preview, voice
/// messages, deleting a profile's local data.
#[test]
#[ignore = "needs the chat core, the network and a scratch folder in CAUTE_E2E_DIR"]
fn later_fixes_on_the_real_core() {
    let (root, core_lib) = environment();
    std::fs::create_dir_all(&root).expect("the scratch folder");
    let mut report = Report::default();
    let mut carol = started("carol", &root, &core_lib).expect("carol starts");
    let mut dave = started("dave", &root, &core_lib).expect("dave starts");

    report.step("the preset contact card can be connected", || {
        let chats = carol.ports.chats.chats(carol.profile).map_err(text)?;
        let card = chats.iter().find(|chat| chat.title == "Ask SimpleX Team").ok_or("a fresh profile has no \"Ask SimpleX Team\"")?;
        check(card.prepared && card.kind == ChatKind::Direct { ready: false }, &format!("the card is not offered for connecting: {card:?}"))?;
        // Looking at its address does not help: the core knows the contact.
        let mark = carol.mark();
        let connected = carol.ports.prepared.connect_prepared(card.chat, false, None).map_err(text)?;
        check(connected == card.chat, "connecting the card returned another chat")?;
        // The request is on its way: the card is no longer waiting for the user.
        carol.wait(mark, MESSAGE, "the card connecting", |event| match event {
            DomainEvent::ChatChanged(chat) if chat.chat == connected && !chat.prepared => Some(()),
            // The SimpleX team's address is a business address that answers
            // at once: the card gives way to a business chat.
            DomainEvent::ChatChanged(chat) if chat.business && chat.title == "Ask SimpleX Team" => Some(()),
            _ => None,
        })
    });

    let friends = report.step("carol and dave connect", || befriend(&carol, &dave));
    let (to_dave, to_carol) = friends.unzip();

    // ---- a group: carol owns it, dave is a member
    let groups = report.step("carol makes a group and dave joins it", || {
        let dave_contact = match need(&to_dave, "the contact")? {
            ChatRef::Direct(contact) => contact,
            other => return Err(format!("not a contact: {other:?}")),
        };
        let details = GroupDetails { display_name: "garden".into(), ..GroupDetails::default() };
        let ChatRef::Group(at_carol) = carol.ports.groups.create(carol.profile, &details, false).map_err(text)? else {
            return Err("the group is not a group".into());
        };
        let mark = (carol.mark(), dave.mark());
        carol.ports.groups.add_member(at_carol, dave_contact, Role::Member).map_err(text)?;
        let at_dave = dave.wait(mark.1, CONNECT, "the invitation", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Group(group), kind: ChatKind::Group { invited: true, .. }, .. }) => Some(*group),
            _ => None,
        })?;
        dave.ports.groups.join(at_dave).map_err(text)?;
        carol.wait(mark.0, CONNECT, "dave connected in the group", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Group(group), kind: ChatKind::Group { members: 2, .. }, .. }) if *group == at_carol => Some(()),
            _ => None,
        })?;
        std::thread::sleep(Duration::from_secs(3));
        Ok((at_carol, at_dave))
    });
    let (garden_carol, garden_dave) = groups.unzip();

    report.step("group events are worded in full and keep their member", || {
        let at_carol = need(&garden_carol, "the group")?;
        let page = carol.ports.chats.messages(ChatRef::Group(at_carol), Page::Latest { count: 50 }).map_err(text)?;
        let events: Vec<String> = page.iter().filter(|m| m.content == Content::Event).map(|m| m.text.to_plain()).collect();
        println!("      carol's group events: {events:?}");
        let connected = page.iter().find(|m| m.content == Content::Event && m.text.to_plain() == "dave connected");
        let connected = connected.ok_or_else(|| format!("no \"dave connected\" among {events:?}"))?;
        check(matches!(&connected.sender, Sender::Member { name, .. } if name == "dave"), "the event lost its member")?;
        // The official app's wording, not the core's ("Full deletion: off").
        check(events.iter().any(|event| event == "Delete for everyone: off"), "the features are not worded as the official app does")?;
        let rows = carol.ports.chats.chats(carol.profile).map_err(text)?;
        let row = rows.iter().find(|row| row.chat == ChatRef::Group(at_carol)).ok_or("no row for the group")?;
        println!("      the row's preview: {:?}", row.last.as_ref().map(|m| m.text.to_plain()));
        Ok(())
    });

    report.step("a report reaches the moderator, survives a reload and can be archived", || {
        let (at_carol, at_dave) = (need(&garden_carol, "the group")?, need(&garden_dave, "the group")?);
        let mark = dave.mark();
        carol.ports.messaging.send(ChatRef::Group(at_carol), outgoing("buy cheap watches")).map_err(text)?;
        let spam = dave.wait_message(mark, ChatRef::Group(at_dave), "the message to report", |m| m.text.to_plain() == "buy cheap watches")?;
        let mark = carol.mark();
        dave.ports.messaging.report(at_dave, spam.id, "spam", "an advertisement").map_err(text)?;
        // The moderator's chat counts the report.
        carol.wait(mark, MESSAGE, "the report counted on the chat", |event| match event {
            DomainEvent::ChatChanged(chat) if chat.chat == ChatRef::Group(at_carol) && chat.stats.reports == 1 => Some(()),
            _ => None,
        })?;
        // It is read from the database (nothing was kept from the event), so
        // this is also what a restart shows; the conversation has no report.
        let listed = carol.ports.reports.list(at_carol, 50).map_err(text)?;
        check(listed.len() == 1, &format!("carol lists {} report(s)", listed.len()))?;
        let got = &listed[0];
        check(got.content == Content::Report { reason: "spam".into() } && got.text.to_plain() == "an advertisement", &format!("the report reads {got:?}"))?;
        check(got.quote.as_ref().is_some_and(|quote| quote.text == "buy cheap watches"), "the report does not quote the reported message")?;
        check(matches!(&got.sender, Sender::Member { name, .. } if name == "dave"), "the reporter is not named")?;
        for (peer, group) in [(&carol, at_carol), (&dave, at_dave)] {
            let page = peer.ports.chats.messages(ChatRef::Group(group), Page::Latest { count: 50 }).map_err(text)?;
            check(page.iter().all(|m| !matches!(m.content, Content::Report { .. })), "a report is among the conversation's messages")?;
        }
        // The reporter finds their own report the same way.
        let own = dave.ports.reports.list(at_dave, 50).map_err(text)?;
        check(own.len() == 1 && own[0].sender == Sender::Me, &format!("dave lists {own:?}"))?;
        let rows = carol.ports.chats.chats(carol.profile).map_err(text)?;
        check(rows.iter().any(|row| row.chat == ChatRef::Group(at_carol) && row.stats.reports == 1), "the chat list does not count the report")?;

        // Archived for the moderator: still listed, marked, not counted.
        let archived = carol.ports.reports.archive(at_carol, &[got.id], false).map_err(text)?;
        check(archived.len() == 1 && archived[0].deletion.is_some(), &format!("archiving returned {archived:?}"))?;
        let listed = carol.ports.reports.list(at_carol, 50).map_err(text)?;
        check(listed.len() == 1 && listed[0].deletion.is_some(), "the archived report is not marked")?;
        let rows = carol.ports.chats.chats(carol.profile).map_err(text)?;
        check(rows.iter().any(|row| row.chat == ChatRef::Group(at_carol) && row.stats.reports == 0), "an archived report is still counted")?;

        // A second report, archived with "all", then deleted.
        let mark = carol.mark();
        dave.ports.messaging.report(at_dave, spam.id, "other", "").map_err(text)?;
        carol.wait(mark, MESSAGE, "the second report counted", |event| match event {
            DomainEvent::ChatChanged(chat) if chat.chat == ChatRef::Group(at_carol) && chat.stats.reports == 1 => Some(()),
            _ => None,
        })?;
        carol.ports.reports.archive_all(at_carol).map_err(text)?;
        let listed = carol.ports.reports.list(at_carol, 50).map_err(text)?;
        check(listed.len() == 2 && listed.iter().all(|r| r.deletion.is_some()), "not every report is archived")?;
        let ids: Vec<_> = listed.iter().map(|r| r.id).collect();
        carol.ports.reports.delete(at_carol, &ids).map_err(text)?;
        check(carol.ports.reports.list(at_carol, 50).map_err(text)?.is_empty(), "deleted reports are still listed")
    });

    report.step("a member's name typed by hand is sent as a mention", || {
        use caute_application::state::Store;
        use caute_application::usecases::messages::SendMessage;
        use caute_domain::Format;
        let (at_carol, at_dave) = (need(&garden_carol, "the group")?, need(&garden_dave, "the group")?);
        // The core's markdown decides what a mention is, quoted names included.
        let parsed = carol.ports.markdown.parse("@'two words' and @dave, hello");
        let names: Vec<&str> = parsed.0.iter().filter_map(|span| match &span.format {
            Format::Mention { member } => Some(member.as_str()),
            _ => None,
        }).collect();
        check(names == ["two words", "dave"], &format!("the core reads the mentions as {names:?}"))?;
        // The use case on the real ports, with the chat list in its state.
        let store = Store::new();
        store.dispatch(&DomainEvent::ChatList { chats: carol.ports.chats.chats(carol.profile).map_err(text)?, tags: Vec::new() });
        let send = SendMessage { messaging: &*carol.ports.messaging, groups: &*carol.ports.groups, markdown: &*carol.ports.markdown, store: &store };
        let mark = dave.mark();
        // Nothing was picked: the message carries no mention of its own.
        send.execute(ChatRef::Group(at_carol), outgoing("@dave please look at this")).map_err(text)?;
        let got = dave.wait_message(mark, ChatRef::Group(at_dave), "the mention", |m| m.text.to_plain() == "@dave please look at this")?;
        check(got.mentions_me, "the receiver is not mentioned by a name typed by hand")?;
        check(got.text.0.iter().any(|span| matches!(&span.format, Format::Mention { member } if member == "dave")), "the name is not formatted as a mention")?;
        // A name nobody has stays text and the message still goes out.
        let mark = dave.mark();
        send.execute(ChatRef::Group(at_carol), outgoing("@nobody is here")).map_err(text)?;
        let plain = dave.wait_message(mark, ChatRef::Group(at_dave), "the message without a mention", |m| m.text.to_plain() == "@nobody is here")?;
        check(!plain.mentions_me, "a name nobody has mentioned the receiver")
    });

    // ---- a group link that shows the group before joining
    let join_by_link = |name: &str, incognito: bool| -> Result<(), String> {
        let details = GroupDetails { display_name: name.to_owned(), description: "Trees and what grows on them.".into(), ..GroupDetails::default() };
        let ChatRef::Group(at_carol) = carol.ports.groups.create(carol.profile, &details, false).map_err(text)? else {
            return Err("the group is not a group".into());
        };
        let link = carol.ports.groups.create_link(at_carol, Role::Member).map_err(text)?;
        println!("      {link}");
        check(link.starts_with("https://"), "the group link is not a short link")?;
        // Dave looks at the link: the group shows itself.
        let planned = dave.ports.connections.plan(dave.profile, &link).map_err(text)?;
        check(matches!(planned.plan, LinkPlan::NewGroup { .. }), &format!("the plan is {:?}", planned.plan))?;
        let preview = planned.preview.ok_or("the link shows no group")?;
        check(preview.group && preview.name == name, &format!("the preview is {preview:?}"))?;
        let mark = dave.mark();
        let prepared = dave.ports.prepared.prepare(dave.profile, &link).map_err(text)?;
        check(matches!(prepared, ChatRef::Group(_)), &format!("prepare gave {prepared:?}"))?;
        let row = dave.wait(mark, MESSAGE, "the prepared group in the list", |event| match event {
            DomainEvent::ChatChanged(chat) if chat.chat == prepared => Some(chat.clone()),
            _ => None,
        })?;
        check(row.prepared && row.title == name && !row.can_send(), &format!("the prepared row is {row:?}"))?;
        // Nothing was sent to the group yet.
        let members_before = carol.ports.groups.members(at_carol).map_err(text)?.len();
        check(members_before == 0, &format!("carol already has {members_before} member(s) before dave joined"))?;
        // Looking again finds the prepared chat instead of making a second one.
        let again = dave.ports.connections.plan(dave.profile, &link).map_err(text)?;
        println!("      the plan for a prepared link: {:?}", again.plan);

        let marks = (carol.mark(), dave.mark());
        let joined = dave.ports.prepared.connect_prepared(prepared, incognito, None).map_err(text)?;
        check(joined == prepared, "connecting the prepared group gave another chat")?;
        dave.wait(marks.1, CONNECT, "dave a member of the group", |event| match event {
            DomainEvent::ChatChanged(Chat { chat, kind: ChatKind::Group { member: true, .. }, prepared: false, .. }) if *chat == prepared => Some(()),
            _ => None,
        })?;
        carol.wait(marks.0, CONNECT, "the new member at carol", |event| match event {
            DomainEvent::ChatChanged(Chat { chat: ChatRef::Group(group), kind: ChatKind::Group { members: 2, .. }, .. }) if *group == at_carol => Some(()),
            _ => None,
        })?;
        std::thread::sleep(Duration::from_secs(2));
        let members = carol.ports.groups.members(at_carol).map_err(text)?;
        let names: Vec<&str> = members.iter().map(|m| m.display_name.as_str()).collect();
        println!("      carol's members: {names:?}");
        if incognito {
            check(names.len() == 1 && names[0] != "dave", &format!("an incognito member shows as {names:?}"))?;
        } else {
            check(names == ["dave"], &format!("the member shows as {names:?}"))?;
        }
        // The joined group works: a message arrives.
        let mark = carol.mark();
        dave.ports.messaging.send(prepared, outgoing("hello from the link")).map_err(text)?;
        carol.wait_message(mark, ChatRef::Group(at_carol), "the member's message", |m| m.text.to_plain() == "hello from the link")?;
        Ok(())
    };
    let plain = join_by_link("orchard", false);
    report.step("a group link shows the group, is prepared and joined", || plain);
    let hidden = join_by_link("meadow", true);
    report.step("a group link is joined incognito", || hidden);

    report.step("a short m4a goes out as a voice message, a film as a video with a preview", || {
        let (to_dave, to_carol) = (need(&to_dave, "the contact")?, need(&to_carol, "the contact")?);
        let Some(tool) = ffmpeg() else {
            println!("      SKIPPED: no ffmpeg on this machine to make the test files with");
            return Ok(());
        };
        let make = |arguments: &[&str], file: &Path| -> Result<(), String> {
            let status = std::process::Command::new(&tool)
                .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi"])
                .args(arguments)
                .arg(file)
                .status()
                .map_err(text)?;
            check(status.success() && file.is_file(), &format!("ffmpeg did not make {}", file.display()))
        };
        let voice = root.join("voice_note.m4a");
        make(&["-i", "sine=frequency=440:duration=3", "-c:a", "aac"], &voice)?;
        let mark = dave.mark();
        let attachment = Attachment { path: voice.clone(), kind: AttachmentKind::Voice };
        let sent = carol.ports.messaging.send(to_dave, Outgoing { attachment: Some(attachment), ..Outgoing::default() }).map_err(text)?;
        check(sent.len() == 1 && sent[0].content == Content::Voice { seconds: 3 }, &format!("the voice message was sent as {:?}", sent.first().map(|m| &m.content)))?;
        let got = dave.wait(mark, MESSAGE, "the voice message", |event| match event {
            DomainEvent::MessagesAdded { chat, messages } if *chat == to_carol => messages.iter().find(|m| matches!(m.content, Content::Voice { .. })).cloned(),
            _ => None,
        })?;
        check(got.content == Content::Voice { seconds: 3 } && got.file.is_some(), &format!("received as {:?}", got.content))?;

        // A sound too long for a voice message is a file.
        let long = root.join("lecture.m4a");
        make(&["-i", "sine=frequency=220:duration=301", "-c:a", "aac", "-b:a", "8k", "-ac", "1", "-ar", "8000"], &long)?;
        let attachment = Attachment { path: long, kind: AttachmentKind::Voice };
        let sent = carol.ports.messaging.send(to_dave, Outgoing { attachment: Some(attachment), ..Outgoing::default() }).map_err(text)?;
        check(sent.len() == 1 && sent[0].content == Content::File, &format!("a long sound was sent as {:?}", sent.first().map(|m| &m.content)))?;

        let film = root.join("clip.mp4");
        make(&["-i", "testsrc=duration=2:size=160x120:rate=10", "-pix_fmt", "yuv420p"], &film)?;
        let mark = dave.mark();
        let attachment = Attachment { path: film, kind: AttachmentKind::Video };
        let sent = carol.ports.messaging.send(to_dave, Outgoing { text: "a film".into(), attachment: Some(attachment), ..Outgoing::default() }).map_err(text)?;
        let Some(Content::Video { preview, seconds }) = sent.first().map(|m| m.content.clone()) else {
            return Err(format!("the film was sent as {:?}", sent.first().map(|m| &m.content)));
        };
        check(seconds == 2 && preview.starts_with("data:image/"), &format!("the video has {seconds} s and the preview {:?}", preview.get(..30)))?;
        let got = dave.wait(mark, MESSAGE, "the video message", |event| match event {
            DomainEvent::MessagesAdded { chat, messages } if *chat == to_carol => messages.iter().find(|m| matches!(m.content, Content::Video { .. })).cloned(),
            _ => None,
        })?;
        check(matches!(&got.content, Content::Video { seconds: 2, preview } if !preview.is_empty()) && got.text.to_plain() == "a film", &format!("received as {:?}", got.content))
    });

    report.step("a chat with 120 unread messages opens at the first and is read page by page", || {
        let (to_dave, to_carol) = (need(&to_dave, "the contact")?, need(&to_carol, "the contact")?);
        // Something read first, so the unread ones do not start the chat.
        let mark = dave.mark();
        carol.ports.messaging.send(to_dave, outgoing("read before")).map_err(text)?;
        let read = dave.wait_message(mark, to_carol, "the first message", |m| m.text.to_plain() == "read before")?;
        dave.ports.chats.mark_read(to_carol).map_err(text)?;
        let mark = dave.mark();
        for n in 1..=120 {
            carol.ports.messaging.send(to_dave, outgoing(&format!("unread {n}"))).map_err(text)?;
        }
        dave.wait(mark, TRANSFER, "the last of 120 messages", |event| match event {
            DomainEvent::MessagesAdded { chat, messages } if *chat == to_carol => messages.iter().find(|m| m.text.to_plain() == "unread 120").map(|_| ()),
            _ => None,
        })?;
        let unread = |peer: &Peer| -> Result<u32, String> {
            let rows = peer.ports.chats.chats(peer.profile).map_err(text)?;
            Ok(rows.iter().find(|row| row.chat == to_carol).map_or(0, |row| row.stats.unread))
        };
        check(unread(&dave)? == 120, &format!("{} unread before opening", unread(&dave)?))?;

        let page = dave.ports.opening.opening(to_carol, 50).map_err(text)?;
        let texts: Vec<String> = page.messages.iter().map(|m| m.text.to_plain()).collect();
        let first = page.first_unread.ok_or("the opening page names no first unread message")?;
        let at = page.messages.iter().position(|m| m.id == first).ok_or("the first unread message is not in the page")?;
        check(texts[at] == "unread 1", &format!("the first unread message is {:?}", texts[at]))?;
        check(page.messages[at - 1].id == read.id, "the message before the first unread one is not the read one")?;
        check(texts.last().is_some_and(|t| t == "unread 50"), &format!("the page ends with {:?}", texts.last()))?;
        check(page.newer == 70, &format!("{} newer messages are said to exist", page.newer))?;
        check(page.reached_start, "a short history before the unread messages is not all loaded")?;
        // Only what the page shows is read.
        let shown: Vec<_> = page.messages.iter().filter(|m| m.is_unread()).map(|m| m.id).collect();
        check(shown.len() == 50, &format!("{} unread messages in the page", shown.len()))?;
        dave.ports.chats.mark_messages_read(to_carol, &shown).map_err(text)?;
        check(unread(&dave)? == 70, &format!("{} unread after reading the page", unread(&dave)?))?;
        // Forward from the page, without a gap, to the end.
        let next = dave.ports.chats.messages(to_carol, Page::After { id: *shown.last().unwrap(), count: 50 }).map_err(text)?;
        check(next.len() == 50 && next[0].text.to_plain() == "unread 51" && next[49].text.to_plain() == "unread 100", "the next page does not continue the first")?;
        let last = dave.ports.chats.messages(to_carol, Page::After { id: next[49].id, count: 50 }).map_err(text)?;
        check(last.len() == 20 && last[19].text.to_plain() == "unread 120", &format!("the last page has {} messages", last.len()))?;
        // Opened again, the chat starts where reading stopped.
        let again = dave.ports.opening.opening(to_carol, 50).map_err(text)?;
        check(again.first_unread == Some(next[0].id) && again.newer == 20, &format!("reopening gives first unread {:?}, {} newer", again.first_unread, again.newer))?;
        dave.ports.chats.mark_read(to_carol).map_err(text)?;
        let read_all = dave.ports.opening.opening(to_carol, 50).map_err(text)?;
        check(read_all.first_unread.is_none() && read_all.newer == 0 && read_all.messages.len() == 50, "a read chat does not open at its newest page")?;
        check(read_all.messages.last().is_some_and(|m| m.text.to_plain() == "unread 120") && !read_all.reached_start, "the newest page is wrong")
    });

    report.step("a second profile is hidden, shown again and deleted from this device only", || {
        let second = dave.ports.profiles.create("dave2", "").map_err(text)?.id;
        dave.ports.profiles.switch(dave.profile, None).map_err(text)?;
        let control = &dave.ports.profile_control;
        check(control.hide(second, "secret").map_err(text)?.hidden, "the profile was not hidden")?;
        check(control.hide(second, "other").is_err(), "a hidden profile was hidden once more")?;
        check(control.unhide(second, "wrong").is_err(), "a wrong password showed the profile")?;
        check(!control.unhide(second, "secret").map_err(text)?.hidden, "the profile was not shown again")?;
        check(control.unhide(second, "secret").is_err(), "a visible profile was shown once more")?;
        control.delete(second, None, false).map_err(text)?;
        let left = dave.ports.profiles.list().map_err(text)?;
        check(left.len() == 1 && left[0].id == dave.profile && left[0].active, &format!("profiles after deleting: {left:?}"))
    });

    report.step("stop both cores", || {
        for peer in [&mut carol, &mut dave] {
            peer.stop_pump();
            peer.ports.session.stop().map_err(text)?;
        }
        Ok(())
    });

    println!("\n=== {} step(s) passed, {} failed", report.passed.len(), report.failed.len());
    for (name, reason) in &report.failed {
        println!("FAILED {name}: {reason}");
    }
    assert!(report.failed.is_empty(), "{} step(s) failed", report.failed.len());
}
