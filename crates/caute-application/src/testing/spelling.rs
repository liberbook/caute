//! The spelling ports in memory: dictionaries that are lists of words.
//! Without [`FakeBackend::with_dictionary`] nothing is installed.

use std::collections::BTreeMap;
use std::time::Duration;

use super::FakeBackend;
use crate::ports::{Dictionary, DictionarySource, InstalledDictionary, PersonalWords, SystemLanguages};
use crate::Result;

#[derive(Default)]
pub(crate) struct SpellingData {
    dictionaries: BTreeMap<String, ListedWords>,
    languages: Vec<String>,
    own: Vec<String>,
    /// Dictionaries opened so far, in order.
    opened: Vec<String>,
    /// Every word looked up so far, in order.
    looked_up: Vec<String>,
}

#[derive(Clone, Default)]
struct ListedWords {
    words: Vec<String>,
    problem: Option<String>,
    /// A word it thinks about for a long time.
    slow: Option<(String, Duration)>,
}

struct OpenWords {
    backend: FakeBackend,
    list: ListedWords,
}

/// Letters to change to turn one word into the other.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, from) in a.chars().enumerate() {
        let mut diagonal = std::mem::replace(&mut row[0], i + 1);
        for (j, to) in b.iter().enumerate() {
            let cost = (diagonal + usize::from(from != *to)).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = std::mem::replace(&mut row[j + 1], cost);
        }
    }
    row[b.len()]
}

impl OpenWords {
    fn think(&self, word: &str) {
        if let Some((_, time)) = self.list.slow.as_ref().filter(|(slow, _)| slow == word) {
            std::thread::sleep(*time);
        }
    }
}

impl Dictionary for OpenWords {
    fn accepts(&self, word: &str) -> bool {
        self.backend.world().spelling.looked_up.push(word.to_owned());
        self.think(word);
        self.list.words.iter().any(|known| known == word || *known == word.to_lowercase())
    }

    fn suggest(&self, word: &str) -> Vec<String> {
        self.think(word);
        let mut near: Vec<(usize, &String)> = self.list.words.iter().map(|known| (distance(word, known), known)).filter(|(far, _)| *far <= 2).collect();
        near.sort_by_key(|(far, _)| *far);
        near.into_iter().map(|(_, known)| known.clone()).collect()
    }
}

impl DictionarySource for FakeBackend {
    fn installed(&self) -> Vec<InstalledDictionary> {
        let world = self.world();
        world.spelling.dictionaries.iter().map(|(tag, list)| InstalledDictionary { tag: tag.clone(), problem: list.problem.clone() }).collect()
    }

    fn open(&self, tag: &str) -> std::result::Result<Box<dyn Dictionary>, String> {
        let mut world = self.world();
        let list = world.spelling.dictionaries.get(tag).cloned().ok_or("There is no such dictionary.")?;
        world.spelling.opened.push(tag.to_owned());
        Ok(Box::new(OpenWords { backend: self.clone(), list }))
    }
}

impl SystemLanguages for FakeBackend {
    fn tags(&self) -> Vec<String> {
        self.world().spelling.languages.clone()
    }
}

impl PersonalWords for FakeBackend {
    fn load(&self) -> Result<Vec<String>> {
        Ok(self.world().spelling.own.clone())
    }

    fn add(&self, word: &str) -> Result<()> {
        let own = &mut self.world().spelling.own;
        if !own.iter().any(|known| known == word) {
            own.push(word.to_owned());
        }
        Ok(())
    }
}

impl FakeBackend {
    /// Installs a dictionary that knows these words, and makes its language
    /// one of the system's.
    #[must_use]
    pub fn with_dictionary(self, tag: &str, words: &str) -> Self {
        let list = ListedWords { words: words.split_whitespace().map(str::to_owned).collect(), ..ListedWords::default() };
        self.world().spelling.languages.push(tag.to_owned());
        self.with_installed(tag, list)
    }

    /// A dictionary that is there but cannot be used, for this reason.
    #[must_use]
    pub fn with_unusable_dictionary(self, tag: &str, problem: &str) -> Self {
        self.with_installed(tag, ListedWords { problem: Some(problem.to_owned()), ..ListedWords::default() })
    }

    fn with_installed(self, tag: &str, list: ListedWords) -> Self {
        self.world().spelling.dictionaries.insert(tag.to_owned(), list);
        self
    }

    /// The system's languages, whatever is installed.
    #[must_use]
    pub fn with_languages(self, tags: &[&str]) -> Self {
        self.world().spelling.languages = tags.iter().map(|tag| (*tag).to_owned()).collect();
        self
    }

    /// The dictionary takes this long over one word.
    #[must_use]
    pub fn with_slow_word(self, tag: &str, word: &str, time: Duration) -> Self {
        if let Some(list) = self.world().spelling.dictionaries.get_mut(tag) {
            list.slow = Some((word.to_owned(), time));
        }
        self
    }

    /// The words the user added.
    pub fn own_words(&self) -> Vec<String> {
        self.world().spelling.own.clone()
    }

    /// The dictionaries loaded so far.
    pub fn opened_dictionaries(&self) -> Vec<String> {
        self.world().spelling.opened.clone()
    }

    /// Every word a dictionary was asked about so far.
    pub fn looked_up_words(&self) -> Vec<String> {
        self.world().spelling.looked_up.clone()
    }
}
