//! Spell checking, as the application needs it from the system: where the
//! dictionaries are, how a word is looked up in one, which languages the
//! user writes in, and the user's own words.
//!
//! Four small concerns, so each can be replaced or left out: the engine that
//! reads a dictionary knows nothing of the user's languages, and neither
//! knows where the personal words are kept. What is a word, which words are
//! looked at and which languages are chosen is decided in
//! [`crate::spelling`], not behind these traits.

use crate::Result;

/// A dictionary found on this system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledDictionary {
    /// Its language as the system names it: `en_US`, `ru_RU`, `ca_ES-valencia`.
    pub tag: String,
    /// Why it cannot be used, in words for the user; `None` when it can.
    pub problem: Option<String>,
}

/// The dictionaries installed on this system.
pub trait DictionarySource: Send + Sync {
    /// What is installed, each language once. Reads folders, loads nothing.
    fn installed(&self) -> Vec<InstalledDictionary>;
    /// Loads a dictionary (tens of milliseconds, a few megabytes). The
    /// error is text for the user.
    fn open(&self, tag: &str) -> std::result::Result<Box<dyn Dictionary>, String>;
}

/// One loaded dictionary. Used from one thread, its own.
pub trait Dictionary: Send {
    /// Whether the word is spelled correctly in this language.
    fn accepts(&self, word: &str) -> bool;
    /// Words the user may have meant, the likeliest first. Can be slow.
    fn suggest(&self, word: &str) -> Vec<String>;
}

/// The languages the user writes in, as the system is set up.
pub trait SystemLanguages: Send + Sync {
    /// Language tags (`en_US`, `ru`), the system's own language first. May
    /// ask the display server; called off the user-interface thread.
    fn tags(&self) -> Vec<String>;
}

/// The user's own words, kept between runs.
pub trait PersonalWords: Send + Sync {
    fn load(&self) -> Result<Vec<String>>;
    /// Keeps a word; harmless when it is there already.
    fn add(&self, word: &str) -> Result<()>;
}

/// No spell checking on this system: no dictionaries, no languages, no
/// words (the null object of all these ports).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoSpelling;

impl DictionarySource for NoSpelling {
    fn installed(&self) -> Vec<InstalledDictionary> {
        Vec::new()
    }

    fn open(&self, tag: &str) -> std::result::Result<Box<dyn Dictionary>, String> {
        Err(format!("There is no dictionary for {tag}."))
    }
}

impl SystemLanguages for NoSpelling {
    fn tags(&self) -> Vec<String> {
        Vec::new()
    }
}

impl PersonalWords for NoSpelling {
    fn load(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn add(&self, _word: &str) -> Result<()> {
        Err(crate::AppError::Unsupported("Keeping words".to_owned()))
    }
}
