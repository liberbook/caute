//! Who reacted: the names shown while the pointer rests on a reaction, and
//! the sheet with all of them.
//!
//! In a group the names are asked from the core, once for each reaction the
//! pointer rests on, and kept until that reaction changes or the chat is
//! left. In a direct chat the two people are known, so nothing is asked.

use std::collections::VecDeque;

use caute_application::ports::Reactor;
use caute_application::{App, Result};
use caute_domain::{ChatKind, ChatRef, MessageId, ProfileId, Reaction, ReactionCount};

use super::settings::fill;
use super::{Presenter, Reply};
use crate::chat_list::title;
use crate::grid::middle_cut;
use crate::modal::{Modal, Sheet, SheetKind};

/// Reactions whose names are kept at once.
const KEPT: usize = 64;
/// Names said while the pointer rests; the sheet has them all.
const NAMES_SAID: usize = 8;
/// The longest a name gets there, in characters.
const NAME_MAX: usize = 24;

/// One reaction whose names were asked for.
#[derive(Debug)]
struct Known {
    message: MessageId,
    /// As it was then: another count, or the user's own added or taken
    /// away, and the names are other ones.
    reaction: ReactionCount,
    /// Which question this is, so that the answer to an older one is not
    /// taken for it.
    asked: u64,
    /// `None` until the answer is there.
    names: Option<Vec<String>>,
}

/// What the presenter knows of who reacted.
#[derive(Debug, Default)]
pub(crate) struct Reactors {
    /// The reaction the pointer rests on.
    hovered: Option<(MessageId, String)>,
    /// The profile and chat all of this is about.
    place: (Option<ProfileId>, Option<ChatRef>),
    known: VecDeque<Known>,
    questions: u64,
}

impl Reactors {
    fn find(&self, message: MessageId, emoji: &str) -> Option<&Known> {
        self.known.iter().find(|known| known.message == message && known.reaction.reaction.0 == emoji)
    }
}

/// The names of those who reacted, the user last and once, as "You": also
/// when the answer left the user out, whose reaction the message shows.
fn names(reactors: Vec<Reactor>, mine: bool) -> Vec<String> {
    let me = mine || reactors.iter().any(|reactor| reactor.me);
    let others = reactors.into_iter().filter(|reactor| !reactor.me).map(|reactor| reactor.name);
    others.chain(me.then(|| "You".to_owned())).collect()
}

/// `👍 Anna, Bob, You`; of many the first ones `and 12 more`, "You" among
/// those said. `None` when nobody is known.
fn tip(emoji: &str, names: &[String]) -> Option<String> {
    let (last, first) = names.split_last()?;
    let said = first.iter().take(NAMES_SAID - 1).chain([last]);
    let said: Vec<String> = said.map(|name| middle_cut(name, NAME_MAX)).collect();
    let more = match names.len() - said.len() {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    Some(format!("{emoji} {}{more}", said.join(", ")))
}

impl Presenter {
    /// The pointer rests on this reaction now, or on none.
    pub(crate) fn hover_reaction(&mut self, at: Option<(MessageId, String)>) {
        // What is under an open layer cannot be pointed at.
        self.reactors.hovered = at.filter(|_| self.modals.is_empty());
        let Some((message, emoji)) = self.reactors.hovered.clone() else {
            return;
        };
        let (Some(ChatRef::Group(group)), Some(reaction)) = (self.open_ref(), self.reaction(message, &emoji).cloned()) else {
            return;
        };
        self.forget_reactors();
        if self.reactors.find(message, &emoji).is_some() {
            return;
        }
        self.reactors.questions += 1;
        let asked = self.reactors.questions;
        if self.reactors.known.len() == KEPT {
            self.reactors.known.pop_front();
        }
        self.reactors.known.push_back(Known { message, reaction, asked, names: None });
        self.ask(move |app, inbox| {
            // Nobody asked aloud, so a failure is not said either: the next
            // time the pointer rests there it is tried again.
            let found = app.queries().reactors(group, message, &Reaction(emoji)).ok();
            inbox.post(Reply::Reactors { asked, found });
            Ok(())
        });
    }

    /// The answer to one question. True when it is what the pointer rests on.
    pub(crate) fn reactors_answer(&mut self, asked: u64, found: Option<Vec<Reactor>>) -> bool {
        let Some(at) = self.reactors.known.iter().position(|known| known.asked == asked) else {
            // The reaction changed or the chat was left meanwhile.
            return false;
        };
        let Some(found) = found else {
            self.reactors.known.remove(at);
            return false;
        };
        let known = &mut self.reactors.known[at];
        known.names = Some(names(found, known.reaction.mine));
        let hovered = self.reactors.hovered.as_ref();
        hovered.is_some_and(|(message, emoji)| (*message, emoji) == (known.message, &known.reaction.reaction.0))
    }

    /// The state changed: names of reactions that are other ones now go, and
    /// all of them with the chat or the profile.
    pub(crate) fn forget_reactors(&mut self) {
        let place = (self.state.active_profile().map(|profile| profile.id), self.open_ref());
        if self.reactors.place != place {
            self.reactors.place = place;
            self.reactors.known.clear();
        }
        let mut known = std::mem::take(&mut self.reactors.known);
        known.retain(|known| self.reaction(known.message, &known.reaction.reaction.0) == Some(&known.reaction));
        self.reactors.known = known;
    }

    /// Who added the reaction the pointer rests on (see
    /// [`crate::Intent::HoverReaction`]), in one line: `👍 Anna, Bob, You`.
    /// `None` while that is not known, and when it rests on none.
    pub fn reaction_tip(&self) -> Option<String> {
        let (message, emoji) = self.reactors.hovered.as_ref().filter(|_| self.modals.is_empty())?;
        let reaction = self.reaction(*message, emoji)?;
        match self.open_ref()? {
            ChatRef::Group(_) => tip(emoji, self.reactors.find(*message, emoji)?.names.as_ref()?),
            _ => tip(emoji, &self.two_people(reaction)),
        }
    }

    fn reaction(&self, message: MessageId, emoji: &str) -> Option<&ReactionCount> {
        self.loaded(message)?.reactions.iter().find(|r| r.reaction.0 == emoji)
    }

    /// Who reacted where only the user and the contact can.
    fn two_people(&self, reaction: &ReactionCount) -> Vec<String> {
        let contact = self.open_chat().filter(|chat| matches!(chat.kind, ChatKind::Direct { .. }));
        let other = contact.filter(|_| reaction.count > u32::from(reaction.mine)).map(title);
        other.into_iter().chain(reaction.mine.then(|| "You".to_owned())).collect()
    }

    /// A job for the worker that finds who added each reaction of a
    /// message: asked from the core in a group, known already elsewhere.
    pub(crate) fn who_reacted(&self, message: MessageId) -> impl FnOnce(&App) -> Result<Vec<(String, Vec<String>)>> + Send + 'static {
        let reactions = self.loaded(message).map(|found| found.reactions.clone()).unwrap_or_default();
        let group = match self.open_ref() {
            Some(ChatRef::Group(group)) => Some(group),
            _ => None,
        };
        // Outside a group the two people are known here; in one they are asked.
        let two = |reaction: &ReactionCount| if group.is_none() { self.two_people(reaction) } else { Vec::new() };
        let known: Vec<(Vec<String>, ReactionCount)> = reactions.into_iter().map(|reaction| (two(&reaction), reaction)).collect();
        move |app| {
            let mut found = Vec::new();
            for (two, ReactionCount { reaction, mine, .. }) in known {
                let who = match group {
                    Some(group) => names(app.queries().reactors(group, message, &reaction)?, mine),
                    None => two,
                };
                found.push((reaction.0, who));
            }
            Ok(found)
        }
    }

    /// The sheet with everyone, by reaction.
    pub(crate) fn show_reactors(&mut self, message: MessageId) {
        if self.loaded(message).is_none() {
            return;
        }
        let job = self.who_reacted(message);
        if !matches!(self.open_ref(), Some(ChatRef::Group(_))) {
            // Nothing is asked, so the sheet is whole at once.
            let reactions = self.loaded(message).map(|found| found.reactions.iter().map(|r| (r.reaction.0.clone(), self.two_people(r))).collect());
            return self.push(Modal::Sheet(Sheet::new(SheetKind::Reactors { message, reactions })));
        }
        self.push(Modal::Sheet(Sheet::new(SheetKind::Reactors { message, reactions: None })));
        self.ask(move |app, inbox| {
            let found = job(app)?;
            fill(inbox, move |kind| {
                if let SheetKind::Reactors { message: of, reactions } = kind {
                    if *of == message {
                        *reactions = Some(found.clone());
                    }
                }
            });
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caute_domain::{MemberId, Timestamp};

    fn reactor(id: i64, name: &str, me: bool) -> Reactor {
        Reactor { member: MemberId(id), name: name.to_owned(), me, at: Timestamp(String::new()) }
    }

    // R5
    #[test]
    fn the_user_is_named_once_and_last_whether_the_answer_has_them_or_not() {
        let with = vec![reactor(1, "alice", true), reactor(2, "bob", false)];
        assert_eq!(names(with, true), ["bob", "You"]);
        assert_eq!(names(vec![reactor(2, "bob", false)], true), ["bob", "You"]);
        assert_eq!(names(vec![reactor(2, "bob", false)], false), ["bob"]);
        // A member who only has the user's name is somebody else.
        assert_eq!(names(vec![reactor(1, "alice", true), reactor(3, "alice", false)], true), ["alice", "You"]);
        assert_eq!(names(vec![reactor(9, "You", false)], false), ["You"]);
        assert!(names(Vec::new(), false).is_empty());
    }

    // R5
    #[test]
    fn many_names_are_cut_and_the_user_stays_among_them() {
        let list = |count: usize| (1..=count).map(|n| format!("m{n}")).collect::<Vec<_>>();
        assert_eq!(tip("👍", &list(2)).as_deref(), Some("👍 m1, m2"));
        assert_eq!(tip("👍", &list(NAMES_SAID)).as_deref(), Some("👍 m1, m2, m3, m4, m5, m6, m7, m8"));
        let mut many = list(30);
        many.push("You".to_owned());
        assert_eq!(tip("👍", &many).as_deref(), Some("👍 m1, m2, m3, m4, m5, m6, m7, You and 23 more"));
        assert_eq!(tip("👍", &[]), None);
        let long = tip("👍", &["n".repeat(400)]).unwrap();
        assert_eq!(long.chars().count(), NAME_MAX + 2);
    }
}
