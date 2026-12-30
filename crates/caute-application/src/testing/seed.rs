//! The data a seeded [`super::FakeBackend`] starts with.

use caute_domain::{
    ChatKind, ChatRef, ConnectionId, ConnectionStage, ContactId, Content, Deletion, Delivery, FileId, FileTransfer,
    GroupId, Member, MemberId, MemberStatus, Message, NotificationMode, PendingConnection, Profile, Quote, Reaction,
    ReactionCount, Role, Sender, Tag, TagId, TransferDirection, TransferState,
};

use super::{ids, rfc3339, FakeContact, FakeProfile, World};
use crate::ports::{Address, ContactDetails, GroupDetails};

/// The seeded received picture (480×320 PNG) and its preview.
const GARDEN: &[u8] = include_bytes!("garden.png");
const GARDEN_PREVIEW: &str = "data:image/png;base64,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";

/// A small picture (48×48 PNG) for the seeded bob.
pub const BOB_PICTURE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAACJ0lEQVR42s3W11oTQRjG8fdyCEkISQggSTbJJqGI9CJNQBApAa/EBlIEpSMWsCEiShVRvByPPOCImWxOd3dm2Mkzz/O/gN/JfO+g8sHf9MRFevwPKZX5ncqcp8bOk2O/kqNnJH3kpz5yqg+fJoZPEvdJx/Gho/g90mFs8IA28EMb+K7dJe1r/fvR/m/Rvj1SpPdrpHc3cmc33PMl3LMT7t6p6P5c0UX6dKPzI63jQ3nH+/LbpO2y9i1a2zsSlNKUtr6FUprSljdQSkNBSmlCza+hlCbUvAmlNKGmTSilKWl6BaU0JY0bUEpDQUppgg3ruI7m8v8/s8Q0wYY1yNAYCWiC9WuQpDHi1QTqVyFPkzPxaAJ1FCRRY8SuCdStgPdNiYCYNf5by+B94WIgRo2/loL47o0AiF3jr10C7/UTArFqim8ugvcWi4CYNVkQ5zIIgNg1xTUvwbtTIiBmja/mBXhXUwzEqPFVUxD3hsvT+KoXIPajkKTxVS1A+H8jQ1NUNY/r/LYc1xRVPoe8v5+AhoKU0njTc1BK403PQimNNzULpTSe5AyU0niS0xDQcF1qLo1Hn4ZUTc7ErHHrzyBbY8SocScoSLomZ2LQuBNTyI/GyFZTGJ9E3jRG1posiOGFOwqy0hTGniKfGiMLjSv2BLbXTwLIVOPSKMjmFjsPMte4tMewXQbHQRaagugj2O6U8yBzTRZkt5oSQKaagshD2G644yALDekKRjfEiNnxp2QAAAAASUVORK5CYII=";

/// A small picture (48×48 PNG) for the seeded carol.
pub const CAROL_PICTURE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAAB30lEQVR42s3Wx1aVMRSG4VwYCiJFunTY9CogvV8OCkrvRelNUHovAhfBiAEj+HbGJycJf87KWu8FPJPsL+Khl+576K4b/e+i205000HX7eiqjS5b0UULOm+msyZ02kgnX9FxAx3Vo8M6dPCF9mvRXg39q0Z/q2i3Eu1UoD/ltF2GtkppswRtFNN6EVojJLzSrBaS8EqzUsAgfzQAeaVZzifhlWYpj0H+aADySrOYS8Irze8cBvmjAcgrza9sEm/RPD89hspOs5DFoMA1MgsNQI40MlPNfCaDHGlkRhqAnGpk+pq5zyRM35QFSF8zm8EgoxduB9LUAGR6byxA+pqZdBKm188CpK+ZTmOQ0S22A2lqADJdBguQvmYqlYTpTlmA9DWTKQwyWk07kKYGIIsNd6eZSGaQxY/CkQYg6/+NC814Eom3/LYC14x9YpCjv5+FBiCvNKOJJLzSjCQwyB8NQF5phuNJeKUZimOQqcboUhtpAHKqkelrBj8yyKlGpqkBKAIamY7mZyyJyGhkYTU/PjAoMhqZWgOQzgsPEKTWDMSQiKRGptD0RzNIff0CByk0AIW9xS5AoTTf35MIuwyBgxSab+8YpN4pF6BQGoDCrmbgIIWmL4pB6g0PHKTQvPYCSdtXFU5Egd4AAAAASUVORK5CYII=";

/// A small picture (48×48 PNG) for the seeded alice.
pub const ALICE_PICTURE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAACAElEQVR42s3WxVZDMRSF4fM4UNwp7pTi7u4U6hR3dy/uztMxYsCInGbce5Nw05W1/gf4Jjk70PI12fw50fSBNb77Gt98DaTX8foXrO7ZW/fkrSU9empID57qe3cV6c5deesiVdy4Kq6d5aQrZxnp0lF6gVnP7Va/vcRvt5yNWU7Hikkno0Wk49HCIxup4NBWcDCST9ofydsbJuXuYqCUJmdnCJTSZG8HQOpoEKSUJmtrEJTSZG0OglKaTASppMncGAClNBnrAZA6GgQppUlf64f/aH5/voMlpklf7QcZGpqAJg1BcjQ0Xk3aSh/I09C4NGYEydTQ2DXm5T7gfVMCIHZN6lIv8L5wMRCjJgVBnPdGAMSuSVnsBd7rJwJi1iQv9ADvLRYAsWsQxLsMIiBmTdI8AXHulACIXZM01w28qykGYtQkIoh/w+VpEme7QexHIUmTgCDR/40MTcJMF/znt2W4Jn46AJL09xPQIEgpTdxUJyiliZvsBKU0sQSklCZmogOU0sT4OkBAw3WpuTTRCJKpobFrosfbQbaGxqiJQpB8DY1FE+Vth9BoaLqaSE8bhExD09YgiOWFGwnS1ES4CSiEGpqGJsLVCrrXz3hQcI0JQXq32HCQhsbkbAXdZTAeFFwT7mgB3Z0yHKShQZDuahoPCq4JswdA2htuOEhDQ/oDSQXEiFPcTMoAAAAASUVORK5CYII=";

/// A small picture (48×48 PNG) for the seeded rust.
pub const RUST_PICTURE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAACFElEQVR42s3WyVYTQRTG8fskSTo9sUYBARVxCglkICEh8UkYRBkUFWVScQBFEVQEFAUnQBkUwcdxxcKVt7rWqa4qu3LqnP8D/DZ1v4Lfl6oOS+5Byf1VdPeL7s9O94fXXsHdLbg7eWc773zvcL55beWczZyzkXW+Zp0v7fZnr08Z+2PGXk/ba2n7Q4r0PmWvJq13Settm7XSZi23kpZarTcJazFhvY6br+LmyxbSQos5HzNfxMy5i+ZzL9BK8+xCFLTSzCJIK83T81HQSvMEQVppZs5FQSvNNAXpoyEgrTSPz0ZBK80jBGmledhswP9o/h79KZec5gGCVGhoEpqpMwYo0tBENfcpSJGGJqQhIKUaGr/mXpMBom9KAsSvuYsg0RcuAeLXTJ42QPTeSID4NRMIEr1+EiB+zfipCIjeYgkQv2aMgoSWQQ7EqSEg0Z2SAPFrRk9GQHQ1JUD8mjsIkthwdZrbjRGQ+1Eo0owgSPp/o0Jzq8EDSf+2AtcQkLq/n4TmJoK00tyoD4NWmmEEaaW5fiIMWmmuIUgrzVCdBxLVCF1qIQ0BKdXQ+DWDCFKtoXFqBmrDUAENjUfTj6DKaGi+mqs1IaiYhsbWXEEQzwsPEMTW9B33QBXT0BgaAvK9foGDGJrLCPK9xSpA5TS9x0LguwyBgxiaHgT57lTgIIamuzoEvqsZOIih6aIg9oYHDmJosH9n75PVcuDAwwAAAABJRU5ErkJggg==";


/// 2026-12-21 12:00:00 UTC.
pub(crate) const FIXED_NOW: i64 = 1_797_854_400;

/// Messages in Bob's chat: more than two pages.
pub(crate) const BOB_HISTORY: usize = 120;

pub(crate) fn security_code(seed: i64) -> String {
    (0..6).map(|i| format!("{:05}", (seed * 7919 + i * 104_729) % 100_000)).collect::<Vec<_>>().join(" ")
}

fn file(world: &mut World, name: &str, size: u64, direction: TransferDirection, state: TransferState) -> FileTransfer {
    let here = direction == TransferDirection::Sending || state == TransferState::Complete;
    FileTransfer {
        id: FileId(world.id()),
        name: name.to_owned(),
        size,
        direction,
        state,
        local_path: here.then(|| name.to_owned()),
        encryption: None,
    }
}

fn member(id: i64, name: &str, role: Role, status: MemberStatus) -> Member {
    Member { image: None, id: MemberId(id), display_name: name.to_owned(), profile_name: name.to_owned(), role, status, blocked_by_me: false, blocked_for_all: false }
}

fn from(member: &Member) -> Sender {
    Sender::Member { id: member.id, name: member.display_name.clone(), role: member.role }
}

/// Adds a message `minutes_ago` before `now`.
fn say(world: &mut World, now: i64, chat: ChatRef, sender: Sender, text: &str, minutes_ago: i64) -> Message {
    let message = world.new_message(sender, text, rfc3339(now - minutes_ago * 60));
    world.append(chat, message.clone()).expect("the seeded chat exists");
    message
}

/// Changes the newest message of a chat.
fn amend(world: &mut World, chat: ChatRef, change: impl FnOnce(&mut Message)) {
    let entry = world.chat_mut(chat).expect("the seeded chat exists");
    if let Some(message) = entry.messages.last_mut() {
        let was_unread = message.is_unread();
        change(message);
        if message.is_unread() && !was_unread {
            entry.chat.stats.unread += 1;
            entry.chat.stats.unread_mentions += u32::from(message.mentions_me);
        }
    }
    world.refresh(chat);
}

fn contact(world: &mut World, id: i64, name: &str, full_name: &str, ready: bool) -> ChatRef {
    let chat = ChatRef::Direct(ContactId(id));
    world.contacts.insert(
        ContactId(id),
        FakeContact {
            details: ContactDetails {
                display_name: name.to_owned(),
                full_name: full_name.to_owned(),
                alias: String::new(),
                verified: false,
                facts: vec![
                    ("Connection".to_owned(), if ready { "ready" } else { "connecting" }.to_owned()),
                    ("Receiving via".to_owned(), "smp11.simplex.im".to_owned()),
                    ("Sending via".to_owned(), "smp8.simplex.im".to_owned()),
                ],
            },
            code: security_code(id),
        },
    );
    world.add_chat(ids::ALICE, chat, ChatKind::Direct { ready }, name);
    chat
}

pub(crate) fn fill(world: &mut World, now: i64) {
    let profile = |id, name: &str, full: &str, active, hidden| Profile {
        image: None,
        id,
        display_name: name.to_owned(),
        full_name: full.to_owned(),
        active,
        hidden,
        notifications: true,
    };
    world.profiles = vec![
        FakeProfile {
            profile: Profile { image: Some(ALICE_PICTURE.to_owned()), ..profile(ids::ALICE, "alice", "Alice Liddell", true, false) },
            password: None,
        },
        FakeProfile { profile: profile(ids::WORK, "work", "Alice at work", false, false), password: None },
        FakeProfile {
            profile: profile(ids::HIDDEN, "incognita", "", false, true),
            password: Some(ids::HIDDEN_PASSWORD.to_owned()),
        },
    ];
    world.tags = vec![
        (ids::ALICE, Tag { id: TagId(1), emoji: Some("👋".to_owned()), text: "Friends".to_owned() }),
        (ids::ALICE, Tag { id: TagId(2), emoji: None, text: "Work".to_owned() }),
    ];
    world.addresses.insert(
        ids::WORK,
        Address { link: "https://simplex.chat/contact#/?v=2-7&smp=smp%3A%2F%2Fwork".to_owned(), auto_accept: true },
    );

    // ---- Bob: a long history, then one of everything.
    let bob = contact(world, 1, "Bob", "Robert Tables", true);
    world.chat_mut(bob).expect("just added").chat.image = Some(BOB_PICTURE.to_owned());
    world.known_links.insert(ids::KNOWN_LINK.to_owned(), bob);
    let special = 16;
    let lines = [
        "How is the garden?",
        "Growing. The tomatoes took over.",
        "Did you read the paper I sent?",
        "Half of it. The second half needs coffee.",
        "Let me know when you are free to talk.",
        "Tomorrow after lunch works for me.",
    ];
    for i in 0..BOB_HISTORY - special {
        let sender = if i % 3 == 1 { Sender::Me } else { Sender::Contact };
        let text = format!("{} ({})", lines[i % lines.len()], i + 1);
        say(world, now, bob, sender, &text, ((BOB_HISTORY - i) * 37) as i64);
    }
    say(world, now, bob, Sender::Contact, "Formatting test: *bold*, _italic_, ~struck~, `let x = 1;` and !1 red! and !3 blue!.", 500);
    say(world, now, bob, Sender::Me, "The door code is #4711# - see https://example.org/map for the way.", 480);
    let asked = say(world, now, bob, Sender::Contact, "Can you send me the report from last week?", 300);
    say(world, now, bob, Sender::Me, "Here it is.", 290);
    amend(world, bob, |m| {
        m.quote = Some(Quote { message: Some(asked.id), author: "Bob".to_owned(), text: asked.text.to_plain() });
        m.delivery = Delivery::Delivered;
    });
    let sent = file(world, "report-week-50.pdf", 482_133, TransferDirection::Sending, TransferState::Complete);
    say(world, now, bob, Sender::Me, "", 289);
    amend(world, bob, |m| {
        m.content = Content::File;
        m.file = Some(sent);
        m.delivery = Delivery::Delivered;
    });
    say(world, now, bob, Sender::Contact, "Thanks! That was quick.", 280);
    amend(world, bob, |m| {
        m.reactions = vec![ReactionCount { reaction: Reaction("👍".to_owned()), count: 1, mine: true }];
    });
    say(world, now, bob, Sender::Me, "I fixed the numbers in section 3.", 270);
    amend(world, bob, |m| {
        m.edited = true;
        m.delivery = Delivery::Delivered;
        m.reactions = vec![ReactionCount { reaction: Reaction("🎉".to_owned()), count: 1, mine: false }];
    });
    say(world, now, bob, Sender::Contact, "Ignore my last message.", 260);
    amend(world, bob, |m| m.deletion = Some(Deletion::ByAuthor));
    say(world, now, bob, Sender::Contact, "A note Carol asked me to pass on: the meeting moved to Friday.", 250);
    amend(world, bob, |m| m.forwarded = true);
    say(world, now, bob, Sender::Contact, "This one will disappear.", 240);
    amend(world, bob, |m| m.disappears_after = Some(3600));
    let photo = file(world, "garden.jpg", 1_843_200, TransferDirection::Receiving, TransferState::Complete);
    // The picture itself, for showing it full size (the fake has no disk).
    world.file_bytes.insert("garden.jpg".to_owned(), GARDEN.to_vec());
    // Stored encrypted, as files are by default.
    let photo = FileTransfer { encryption: Some(("key".to_owned(), "nonce".to_owned())), ..photo };
    say(world, now, bob, Sender::Contact, "The tomatoes, as promised 🍅", 200);
    amend(world, bob, |m| {
        m.content = Content::Image { preview: GARDEN_PREVIEW.to_owned() };
        m.file = Some(photo);
    });
    let voice = file(world, "voice_20261221.m4a", 38_112, TransferDirection::Receiving, TransferState::Complete);
    say(world, now, bob, Sender::Contact, "", 190);
    amend(world, bob, |m| {
        m.content = Content::Voice { seconds: 14 };
        m.file = Some(voice);
    });
    say(world, now, bob, Sender::Me, "Lovely. 日本語のテキストも折り返します and emoji 👩‍🚀🚀 too.", 120);
    amend(world, bob, |m| m.delivery = Delivery::Delivered);
    say(world, now, bob, Sender::Contact, "Read this: https://simplex.chat/blog", 90);
    amend(world, bob, |m| {
        m.content = Content::Link { title: "SimpleX Chat blog".to_owned(), uri: "https://simplex.chat/blog".to_owned() };
    });
    let offered = file(world, "minutes.pdf", 220_400, TransferDirection::Receiving, TransferState::Offered);
    say(world, now, bob, Sender::Contact, "Minutes of the meeting", 30);
    amend(world, bob, |m| {
        m.content = Content::File;
        m.file = Some(offered);
        m.delivery = Delivery::Unread;
    });
    say(world, now, bob, Sender::Contact, "Are you coming on Friday?", 12);
    amend(world, bob, |m| m.delivery = Delivery::Unread);
    if let Ok(entry) = world.chat_mut(bob) {
        entry.chat.favorite = true;
        entry.chat.tags = vec![TagId(1)];
    }

    // ---- Carol and Mallory.
    let carol = contact(world, 2, "Carol", "", true);
    world.chat_mut(carol).expect("just added").chat.image = Some(CAROL_PICTURE.to_owned());
    say(world, now, carol, Sender::Contact, "Lunch on Thursday?", 60 * 26);
    say(world, now, carol, Sender::Me, "Yes, the usual place.", 60 * 25);
    amend(world, carol, |m| m.delivery = Delivery::Delivered);
    if let Ok(entry) = world.chat_mut(carol) {
        entry.chat.tags = vec![TagId(1), TagId(2)];
    }
    let mallory = contact(world, 3, "Mallory", "", false);
    if let Ok(entry) = world.chat_mut(mallory) {
        entry.chat.updated_at = rfc3339(now - 60 * 60 * 30);
    }

    // ---- A group where the user is an admin.
    let members = vec![
        Member { image: Some(CAROL_PICTURE.to_owned()), ..member(11, "carol", Role::Owner, MemberStatus::Active) },
        Member { image: Some(BOB_PICTURE.to_owned()), ..member(12, "bob", Role::Member, MemberStatus::Active) },
        member(13, "erin", Role::Moderator, MemberStatus::Active),
        member(14, "frank", Role::Observer, MemberStatus::Active),
        member(15, "grace", Role::Member, MemberStatus::Left),
    ];
    world.add_chat(ids::ALICE, ids::RUST, ChatKind::Group { my_role: Role::Admin, member: true, invited: false, members: 5 }, "Rust friends").chat.image =
        Some(RUST_PICTURE.to_owned());
    world.groups.insert(
        GroupId(1),
        GroupDetails {
            display_name: "Rust friends".to_owned(),
            full_name: "People who like crabs".to_owned(),
            description: "Questions, answers and bad puns.".to_owned(),
            welcome: "Welcome! Be kind and paste code in backticks.".to_owned(),
            link: None,
        },
    );
    let talk = [
        (0, "Has anyone tried the new borrow checker?"),
        (1, "Yes, it accepted code I was sure was wrong."),
        (2, "That is how it gets you."),
        (0, "I will write up what I found."),
    ];
    for round in 0..7 {
        for (index, (who, text)) in talk.iter().enumerate() {
            let ago = (7 - round) * 180 - index as i64 * 7;
            let text = format!("{text} [{}]", round * talk.len() as i64 + index as i64 + 1);
            say(world, now, ids::RUST, from(&members[*who]), &text, ago);
        }
        say(world, now, ids::RUST, Sender::Me, "Noted, thanks.", (7 - round) * 180 - 40);
    }
    say(world, now, ids::RUST, from(&members[3]), "Buy cheap coins at http://spam.example", 25);
    say(world, now, ids::RUST, from(&members[1]), "@alice can you review my patch today?", 20);
    amend(world, ids::RUST, |m| {
        m.mentions_me = true;
        m.delivery = Delivery::Unread;
    });
    say(world, now, ids::RUST, from(&members[0]), "Release notes are ready, see the wiki.", 8);
    amend(world, ids::RUST, |m| m.delivery = Delivery::Unread);
    world.members.insert(GroupId(1), members);

    // ---- A read-only group, a group the user left.
    world.add_chat(ids::ALICE, ids::NEWS, ChatKind::Group { my_role: Role::Observer, member: true, invited: false, members: 240 }, "Announcements");
    let editor = member(21, "editor", Role::Owner, MemberStatus::Active);
    say(world, now, ids::NEWS, from(&editor), "Version 7.1 is out.", 60 * 50);
    world.members.insert(GroupId(2), vec![editor]);
    world.groups.insert(GroupId(2), GroupDetails { display_name: "Announcements".to_owned(), ..GroupDetails::default() });
    if let Ok(entry) = world.chat_mut(ids::NEWS) {
        entry.chat.notifications = NotificationMode::Muted;
    }
    world.add_chat(ids::ALICE, ids::OLD, ChatKind::Group { my_role: Role::Member, member: false, invited: false, members: 3 }, "Old project");
    let lead = member(31, "lead", Role::Owner, MemberStatus::Active);
    say(world, now, ids::OLD, from(&lead), "Thanks everyone, the project is done.", 60 * 24 * 40);
    world.members.insert(GroupId(3), vec![lead]);
    world.groups.insert(GroupId(3), GroupDetails { display_name: "Old project".to_owned(), ..GroupDetails::default() });

    // ---- Notes, a request, a pending connection.
    world.add_chat(ids::ALICE, ids::NOTES, ChatKind::Notes, "Private notes");
    say(world, now, ids::NOTES, Sender::Me, "Shopping: bread, olive oil, batteries.", 60 * 9);
    say(world, now, ids::NOTES, Sender::Me, "Idea: a lighter chat client.", 60 * 7);
    world.add_chat(ids::ALICE, ids::REQUEST, ChatKind::Request, "Dave");
    if let Ok(entry) = world.chat_mut(ids::REQUEST) {
        entry.chat.updated_at = rfc3339(now - 60 * 45);
    }
    let pending = PendingConnection {
        id: ConnectionId(1),
        stage: ConnectionStage::LinkCreated,
        initiated: true,
        link: Some("https://simplex.chat/invitation#/?v=2-7&smp=smp%3A%2F%2Fmine".to_owned()),
        incognito: false,
    };
    world.add_chat(ids::ALICE, ids::PENDING, ChatKind::Connection(pending), "");
    if let Ok(entry) = world.chat_mut(ids::PENDING) {
        entry.chat.updated_at = rfc3339(now - 60 * 60 * 5);
    }

    // ---- The other profiles.
    let boss = ChatRef::Direct(ContactId(10));
    world.contacts.insert(
        ContactId(10),
        FakeContact {
            details: ContactDetails { display_name: "Boss".to_owned(), ..ContactDetails::default() },
            code: security_code(10),
        },
    );
    world.add_chat(ids::WORK, boss, ChatKind::Direct { ready: true }, "Boss");
    say(world, now, boss, Sender::Contact, "Status report by Monday, please.", 60 * 3);
    world.add_chat(ids::WORK, ChatRef::Notes(2), ChatKind::Notes, "Private notes");
    world.add_chat(ids::HIDDEN, ChatRef::Notes(3), ChatKind::Notes, "Private notes");
}

/// One standard conversation of 42 messages, as a direct chat ("Dana")
/// and as a group ("Hikers"), for the screenshots and the demo: one-liners
/// and long messages, a link, a file, a picture with and one without a
/// caption, a quote, reactions, edited, forwarded and timed marks, runs.
/// A day old, so they sort under the other chats. Only in the demo
/// ([`super::FakeBackend::demo`]): tests count the seeded chats.
pub(crate) fn standard_conversation(world: &mut World, now: i64) {
    let now = now - 60 * 60 * 24;
    // (who, text, minutes ago); who: 0 = me, 1.. = the others.
    const LINES: [(usize, &str, i64); 42] = [
        (1, "Morning!", 240),
        (0, "Hi :)", 239),
        (1, "Are we still on for the hike on Saturday?", 238),
        (0, "Yes. Weather looks fine so far.", 236),
        (2, "Count me in", 235),
        (2, "I can drive, the car has room for four people and the boots fit in the back if we put the rucksacks on the roof.", 235),
        (1, "ok", 230),
        (3, "Which trail?", 229),
        (0, "The ridge loop, about 14 km. https://maps.example.org/trails/ridge-loop-north-14km?start=car-park&return=valley", 228),
        (3, "Nice", 227),
        (1, "Steep?", 226),
        (0, "Only the first hour. After the hut it is mostly flat along the ridge and then a long easy descent through the woods back to the car park, with a stop at the lake if anyone wants to swim.", 224),
        (2, "Swim in October? Brave.", 223),
        (2, "I'll bring a towel anyway", 223),
        (2, "and soup", 222),
        (1, "👍", 220),
        (3, "What time do we leave?", 180),
        (0, "8:00 from the station.", 179),
        (3, "Early...", 178),
        (1, "Worth it for the light on the ridge.", 177),
        (0, "Here is the map I printed last time.", 175),
        (2, "Thanks!", 170),
        (1, "Got it", 169),
        (3, "Can someone bring a spare head torch? Mine broke on the last trip and the shop is closed until Monday.", 120),
        (0, "I have two.", 118),
        (3, "Great, thank you", 117),
        (2, "Do we need to book the hut for lunch or is it first come first served this late in the season?", 90),
        (1, "No booking.", 88),
        (1, "But they close the kitchen at 14:00.", 88),
        (0, "Then we should be at the hut by 13:00 at the latest.", 86),
        (2, "Agreed", 85),
        (3, "Photo from the last time we were up there", 60),
        (1, "Wow", 58),
        (0, "That view!", 57),
        (2, "Same place?", 56),
        (3, "Yes, just past the second cairn.", 55),
        (3, "", 55),
        (3, "There is a bench there now", 55),
        (3, "and a little box with a logbook, we should sign it", 54),
        (1, "See you Saturday", 20),
        (0, "See you!", 19),
        (2, "🥾", 5),
    ];
    let dana = ChatRef::Direct(ContactId(40));
    world.contacts.insert(
        ContactId(40),
        FakeContact { details: ContactDetails { display_name: "Dana".to_owned(), ..ContactDetails::default() }, code: security_code(40) },
    );
    world.add_chat(ids::ALICE, dana, ChatKind::Direct { ready: true }, "Dana");
    let group = ChatRef::Group(GroupId(9));
    let members = vec![
        Member { image: Some(CAROL_PICTURE.to_owned()), ..member(91, "dana", Role::Owner, MemberStatus::Active) },
        member(92, "erin", Role::Member, MemberStatus::Active),
        Member { image: Some(BOB_PICTURE.to_owned()), ..member(93, "frank", Role::Member, MemberStatus::Active) },
    ];
    world.add_chat(ids::ALICE, group, ChatKind::Group { my_role: Role::Admin, member: true, invited: false, members: 4 }, "Hikers");
    world.groups.insert(GroupId(9), GroupDetails { display_name: "Hikers".to_owned(), ..GroupDetails::default() });
    for (chat, is_group) in [(dana, false), (group, true)] {
        let mut quoted = None;
        for (index, (who, text, ago)) in LINES.iter().enumerate() {
            let sender = match (*who, is_group) {
                (0, _) => Sender::Me,
                (_, false) => Sender::Contact,
                (n, true) => from(&members[n - 1]),
            };
            let message = say(world, now, chat, sender, text, *ago);
            if index == 2 {
                quoted = Some(message.clone());
            }
            match index {
                3 => amend(world, chat, |m| {
                    let asked = quoted.clone().expect("set");
                    m.quote = Some(Quote { message: Some(asked.id), author: if is_group { "dana" } else { "Dana" }.to_owned(), text: asked.text.to_plain() });
                    m.delivery = Delivery::Delivered;
                }),
                5 => amend(world, chat, |m| m.edited = true),
                12 => amend(world, chat, |m| {
                    m.reactions = vec![ReactionCount { reaction: Reaction("😂".to_owned()), count: 2, mine: true }];
                }),
                14 => amend(world, chat, |m| m.forwarded = true),
                20 => {
                    let sent = file(world, "ridge-loop-map.pdf", 1_482_133, TransferDirection::Sending, TransferState::Complete);
                    amend(world, chat, |m| {
                        m.content = Content::File;
                        m.file = Some(sent);
                        m.delivery = Delivery::Delivered;
                    });
                }
                26 => amend(world, chat, |m| m.disappears_after = Some(86_400)),
                31 => {
                    let photo = file(world, "ridge.png", 843_200, TransferDirection::Receiving, TransferState::Complete);
                    amend(world, chat, |m| {
                        m.content = Content::Image { preview: include_str!("ux_photo.b64").trim().to_owned() };
                        m.file = Some(photo);
                    });
                }
                36 => {
                    let photo = file(world, "bench.png", 512_000, TransferDirection::Receiving, TransferState::Complete);
                    amend(world, chat, |m| {
                        m.content = Content::Image { preview: include_str!("ux_photo.b64").trim().to_owned() };
                        m.file = Some(photo);
                    });
                }
                32 => amend(world, chat, |m| {
                    m.reactions = vec![
                        ReactionCount { reaction: Reaction("❤️".to_owned()), count: 3, mine: false },
                        ReactionCount { reaction: Reaction("👍".to_owned()), count: 1, mine: true },
                    ];
                }),
                _ if *who == 0 => amend(world, chat, |m| m.delivery = Delivery::Delivered),
                _ => {}
            }
        }
    }
    world.members.insert(GroupId(9), members);
}

/// The designs' sample conversation (docs/design/terminal-chat-design-update.html):
/// the group "Reading group" of 34 members, a day with a file and a quoted
/// reply, then the next day after 20 hours of quiet with an offered file
/// and two unread messages of two members whose long names share their
/// first eight characters; and the group "Ethics" with a message of the
/// user's that could not be sent and one unread reply. Relative to `now`
/// so they are the newest chats and the second day is today. Only in the demo.
pub(crate) fn reading_group(world: &mut World, now: i64) {
    let group = ChatRef::Group(GroupId(77));
    let members = vec![
        member(771, "anna", Role::Owner, MemberStatus::Active),
        member(772, "mira", Role::Member, MemberStatus::Active),
        member(773, "alexander-pavlovsky", Role::Member, MemberStatus::Active),
        member(774, "alexander-petrovsky", Role::Member, MemberStatus::Active),
    ];
    world.add_chat(ids::ALICE, group, ChatKind::Group { my_role: Role::Member, member: true, invited: false, members: 34 }, "Reading group");
    world.groups.insert(GroupId(77), GroupDetails { display_name: "Reading group".to_owned(), ..GroupDetails::default() });
    // Minutes before `now` (10:42 in the mock-up): mira's message 11
    // minutes ago (10:31), the first day's last message 20 h 9 min before
    // it (14:22), anna 78 minutes before that (13:04).
    const MIRA: i64 = 11;
    const ME: i64 = MIRA + 20 * 60 + 9;
    const ANNA: i64 = ME + 78;
    let audiobook = file(world, "critique-of-pure-reason-audiobook.rar", 188 * 1024 * 1024, TransferDirection::Receiving, TransferState::Complete);
    let anna_file = say(world, now, group, from(&members[0]), "", ANNA);
    amend(world, group, |m| {
        m.content = Content::File;
        m.file = Some(audiobook);
    });
    say(world, now, group, from(&members[0]), "Audiobook version, for anyone who prefers listening.", ANNA);
    say(
        world,
        now,
        group,
        Sender::Me,
        "I grabbed it too. Lately I re-encode audiobooks to Opus at 32 kbps: the loss is barely audible and it takes a quarter of the space.",
        ME,
    );
    amend(world, group, |m| {
        m.quote = Some(Quote { message: Some(anna_file.id), author: "anna".to_owned(), text: "critique-of-pure-reason-audiobook.rar".to_owned() });
        m.delivery = Delivery::Delivered;
    });
    say(world, now, group, from(&members[1]), "*Next session*: Sunday 27 December, 12:00", MIRA);
    let pdf = file(world, "kant-session-27-12.pdf", 2_411_724, TransferDirection::Receiving, TransferState::Offered);
    say(world, now, group, from(&members[1]), "", MIRA);
    amend(world, group, |m| {
        m.content = Content::File;
        m.file = Some(pdf);
    });
    say(world, now, group, Sender::Me, "Thanks, see you Sunday.", MIRA - 1);
    amend(world, group, |m| m.delivery = Delivery::Delivered);
    say(world, now, group, from(&members[2]), "Can someone share the notes from last time?", 2);
    amend(world, group, |m| m.delivery = Delivery::Unread);
    let notes = file(world, "notes-session-20-12.pdf", 1_153_434, TransferDirection::Receiving, TransferState::Offered);
    say(world, now, group, from(&members[3]), "", 1);
    amend(world, group, |m| {
        m.content = Content::File;
        m.file = Some(notes);
        m.delivery = Delivery::Unread;
    });
    world.members.insert(GroupId(77), members);

    let ethics = ChatRef::Group(GroupId(78));
    let tomas = member(781, "tomas", Role::Member, MemberStatus::Active);
    world.add_chat(ids::ALICE, ethics, ChatKind::Group { my_role: Role::Member, member: true, invited: false, members: 12 }, "Ethics");
    world.groups.insert(GroupId(78), GroupDetails { display_name: "Ethics".to_owned(), ..GroupDetails::default() });
    say(world, now, ethics, Sender::Me, "Could we move the seminar to Thursday?", 125);
    amend(world, ethics, |m| m.delivery = Delivery::Failed("no server answered".to_owned()));
    say(world, now, ethics, from(&tomas), "we start at 20:00", 120);
    amend(world, ethics, |m| m.delivery = Delivery::Unread);
    world.members.insert(GroupId(78), vec![tomas]);
}
