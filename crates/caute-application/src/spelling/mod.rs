//! Spell checking of a message being written.
//!
//! * [`words`] - which parts of a text are words to check.
//! * [`language`] - alphabets, and which installed dictionaries are used.
//! * [`desk`] - the [`SpellingDesk`]: loads dictionaries and answers
//!   questions about words on threads of its own, so whoever asks never waits.
//!
//! Nothing is loaded before the first question. Words are never logged and
//! leave this module only in answers; the only ones written down are those
//! the user adds to the personal list ([`crate::usecases::spelling`]).

pub mod desk;
pub mod language;
pub mod words;

pub use desk::{Answer, DictionaryState, Judged, Limits, Overview, SpellingDesk};
pub use language::LanguageChoices;
