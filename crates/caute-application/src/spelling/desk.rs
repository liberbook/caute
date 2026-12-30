//! The spelling desk: takes questions about words and answers them later.
//!
//! Every loaded dictionary has a thread of its own (a clerk), and one more
//! thread, the desk's, hands out the questions and waits for the answers
//! with a time limit. A clerk that does not answer in time is left behind
//! with its dictionary: a thread cannot be stopped from outside, but nobody
//! waits for it and the other languages go on. All threads sleep while
//! nothing is asked, and none exists before the first question.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use super::language::{self, LanguageChoices, Script};
use super::words;
use crate::ports::{DictionarySource, InstalledDictionary, PersonalWords, SystemLanguages};

/// How long a clerk may take before its dictionary is given up. All far
/// above what a healthy dictionary needs (50 ms, some microseconds, 100 ms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub load: Duration,
    /// For a handful of words ([`BATCH`]).
    pub check: Duration,
    pub suggest: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { load: Duration::from_secs(30), check: Duration::from_secs(2), suggest: Duration::from_secs(8) }
    }
}

/// Words given to a clerk at a time.
const BATCH: usize = 64;
/// Suggestions offered for a word.
pub const SUGGESTIONS: usize = 5;
/// Room for the affix and compound recursion of the engine; only what is
/// used of it takes memory.
const CLERK_STACK: usize = 16 * 1024 * 1024;

/// A word that was looked up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    pub word: String,
    /// The misspelled parts of it: none, all of it, or parts of a
    /// hyphenated word. Byte ranges within `word`.
    pub wrong: Vec<Range<usize>>,
}

/// A dictionary as the settings show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryState {
    pub tag: String,
    pub name: String,
    pub on: bool,
    /// Why it is not used although it is there.
    pub problem: Option<String>,
}

/// What there is to check with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overview {
    pub dictionaries: Vec<DictionaryState>,
    /// Languages of the system without a dictionary: their names, and the
    /// package that usually brings one.
    pub missing: Vec<(String, String)>,
    /// How many words the user added.
    pub own_words: usize,
}

/// An answer of the desk, given on one of its threads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// To [`SpellingDesk::check`], with the number the question came with.
    Checked { epoch: u64, words: Vec<Judged> },
    /// To [`SpellingDesk::suggest`], with its number.
    Suggested { ticket: u64, words: Vec<String> },
    Overview(Overview),
}

enum Order {
    Choose(LanguageChoices),
    Check { epoch: u64, words: Vec<String> },
    Suggest { ticket: u64, word: String },
    Accept { word: String, kept: bool },
    Overview,
    Idle(Sender<()>),
}

/// What the desk works with.
#[derive(Clone)]
pub(crate) struct Tools {
    pub dictionaries: Arc<dyn DictionarySource>,
    pub languages: Arc<dyn SystemLanguages>,
    pub words: Arc<dyn PersonalWords>,
}

type Reply = Box<dyn Fn(Answer) + Send>;

/// Where questions about words are handed in. No method waits for anything;
/// answers come through the function given to [`crate::App::spelling`].
pub struct SpellingDesk {
    orders: Sender<Order>,
    /// What the desk's thread starts with, until the first question.
    asleep: Option<Room>,
}

impl std::fmt::Debug for SpellingDesk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpellingDesk").field("started", &self.asleep.is_none()).finish_non_exhaustive()
    }
}

impl SpellingDesk {
    pub(crate) fn new(tools: Tools, limits: Limits, reply: impl Fn(Answer) + Send + 'static) -> Self {
        let (orders, queue) = channel();
        let room = Room {
            queue,
            reply: Box::new(reply),
            limits,
            choices: LanguageChoices::default(),
            open: None,
            stopped: BTreeMap::new(),
            accepted: None,
            own_words: 0,
            tools,
        };
        Self { orders, asleep: Some(room) }
    }

    fn order(&mut self, order: Order) {
        if let Some(room) = self.asleep.take() {
            // Without a thread there is no checking, and nothing else fails.
            let _ = std::thread::Builder::new().name("caute-spell".to_owned()).spawn(move || room.work());
        }
        let _ = self.orders.send(order);
    }

    /// Which dictionaries the user switched on or off. Starts nothing.
    pub fn choose(&mut self, choices: LanguageChoices) {
        match &mut self.asleep {
            Some(room) => room.choices = choices,
            None => self.order(Order::Choose(choices)),
        }
    }

    /// Asks which of `words` are misspelled; an empty list only gets the
    /// dictionaries ready. `epoch` comes back with the answer.
    pub fn check(&mut self, epoch: u64, words: Vec<String>) {
        self.order(Order::Check { epoch, words });
    }

    /// Asks for up to [`SUGGESTIONS`] corrections of a word.
    pub fn suggest(&mut self, ticket: u64, word: String) {
        self.order(Order::Suggest { ticket, word });
    }

    /// Takes a word as correct from now on, until the program ends. `kept`:
    /// it was also added to the user's own words.
    pub fn accept(&mut self, word: String, kept: bool) {
        self.order(Order::Accept { word, kept });
    }

    /// Asks what there is to check with, looking at the system anew.
    pub fn overview(&mut self) {
        self.order(Order::Overview);
    }

    /// Whether anything was asked yet (dictionaries may be loaded).
    pub fn is_started(&self) -> bool {
        self.asleep.is_none()
    }

    /// Waits until everything asked so far was answered. For tests and
    /// scripted runs; a front end never needs it.
    pub fn wait_idle(&mut self) {
        if self.is_started() {
            let (done, wait) = channel();
            self.order(Order::Idle(done));
            let _ = wait.recv();
        }
    }
}

// ---------------------------------------------------------------- clerks

enum Question {
    Check(Vec<String>),
    Suggest(String),
}

enum Finding {
    Opened(Result<(), String>),
    Accepts(Vec<bool>),
    Suggests(Vec<String>),
}

/// A dictionary with its thread. Dropping it ends the thread as soon as it
/// has finished what it is doing.
struct Clerk {
    tag: String,
    script: Script,
    questions: Sender<Question>,
    findings: Receiver<Finding>,
}

/// Why a clerk is given up, in words for the settings.
const TOO_SLOW: &str = "It took too long to answer and is not used until the program starts again.";
const BROKEN: &str = "It failed and is not used until the program starts again.";

impl Clerk {
    /// Starts loading a dictionary; the first finding says how that went.
    fn hire(source: Arc<dyn DictionarySource>, tag: &str) -> Self {
        let (questions, asked) = channel::<Question>();
        let (found, findings) = channel();
        let name = tag.to_owned();
        let _ = std::thread::Builder::new().name(format!("caute-spell-{tag}")).stack_size(CLERK_STACK).spawn(move || {
            let dictionary = match source.open(&name) {
                Ok(dictionary) => dictionary,
                Err(problem) => {
                    let _ = found.send(Finding::Opened(Err(problem)));
                    return;
                }
            };
            let _ = found.send(Finding::Opened(Ok(())));
            for question in asked {
                let finding = match question {
                    Question::Check(words) => Finding::Accepts(words.iter().map(|word| dictionary.accepts(word)).collect()),
                    Question::Suggest(word) => Finding::Suggests(dictionary.suggest(&word)),
                };
                if found.send(finding).is_err() {
                    return;
                }
            }
        });
        Self { tag: tag.to_owned(), script: Script::of_language(tag), questions, findings }
    }

    fn ask(&self, question: Question) {
        let _ = self.questions.send(question);
    }

    fn wait(&self, limit: Duration) -> Result<Finding, &'static str> {
        use std::sync::mpsc::RecvTimeoutError as E;
        self.findings.recv_timeout(limit).map_err(|error| match error {
            E::Timeout => TOO_SLOW,
            E::Disconnected => BROKEN,
        })
    }
}

// ------------------------------------------------------------ the desk's thread

/// The desk's own thread and all it knows.
struct Room {
    queue: Receiver<Order>,
    reply: Reply,
    tools: Tools,
    limits: Limits,
    choices: LanguageChoices,
    /// The clerks at work, in the order of the user's languages; `None`:
    /// to be found out anew before the next question.
    open: Option<Vec<Clerk>>,
    /// Dictionaries given up in this run, and why.
    stopped: BTreeMap<String, String>,
    /// The user's words and those ignored in this run, once read.
    accepted: Option<HashSet<String>>,
    own_words: usize,
}

/// The form in which words are compared and looked up: the typewriter
/// apostrophe and hyphen, as dictionaries have them.
fn plain(word: &str) -> String {
    word.chars()
        .map(|ch| match ch {
            '\u{2019}' => '\'',
            ch if words::is_hyphen(ch) => '-',
            ch => ch,
        })
        .collect()
}

impl Room {
    fn work(mut self) {
        while let Ok(order) = self.queue.recv() {
            match order {
                Order::Choose(choices) => {
                    self.choices = choices;
                    self.rearrange();
                }
                Order::Check { epoch, words } => {
                    let words = self.check(words);
                    (self.reply)(Answer::Checked { epoch, words });
                }
                Order::Suggest { ticket, word } => {
                    let words = self.suggest(&word);
                    (self.reply)(Answer::Suggested { ticket, words });
                }
                Order::Accept { word, kept } => {
                    let new = self.accepted().insert(plain(&word));
                    self.own_words += usize::from(new && kept);
                }
                Order::Overview => {
                    let overview = self.overview();
                    (self.reply)(Answer::Overview(overview));
                }
                Order::Idle(done) => drop(done),
            }
        }
    }

    /// Reads the user's words at the first need. A list that cannot be read
    /// counts as empty: words are then marked, nothing is lost.
    fn accepted(&mut self) -> &mut HashSet<String> {
        if self.accepted.is_none() {
            let own: HashSet<String> = self.tools.words.load().unwrap_or_default().iter().map(|word| plain(word)).collect();
            self.own_words = own.len();
            self.accepted = Some(own);
        }
        self.accepted.get_or_insert_with(HashSet::new)
    }

    /// Whether the user said the word is right: as written, or (at the
    /// start of a sentence) with a capital the added word has not.
    fn is_accepted(&mut self, word: &str) -> bool {
        let accepted = self.accepted();
        accepted.contains(word) || {
            let mut chars = word.chars();
            let first = chars.next().map(|ch| ch.to_lowercase().to_string()).unwrap_or_default();
            accepted.contains(&(first + chars.as_str()))
        }
    }

    fn installed(&self) -> Vec<InstalledDictionary> {
        self.tools.dictionaries.installed()
    }

    /// Lets go of the dictionaries not wanted any more; new ones are loaded
    /// at the next question.
    fn rearrange(&mut self) {
        if self.open.is_some() {
            let wanted = language::enabled(&self.installed(), &self.tools.languages.tags(), &self.choices);
            if let Some(open) = &mut self.open {
                open.retain(|clerk| wanted.contains(&clerk.tag));
            }
            self.load(&wanted);
        }
    }

    /// The clerks to ask, after loading what is needed.
    fn clerks(&mut self) -> &mut Vec<Clerk> {
        if self.open.is_none() {
            let wanted = language::enabled(&self.installed(), &self.tools.languages.tags(), &self.choices);
            self.load(&wanted);
        }
        self.open.get_or_insert_with(Vec::new)
    }

    /// Opens the wanted dictionaries that are not open yet, all at once.
    fn load(&mut self, wanted: &[String]) {
        let mut have = self.open.take().unwrap_or_default();
        let new: Vec<Clerk> = wanted
            .iter()
            .filter(|tag| !self.stopped.contains_key(*tag) && !have.iter().any(|clerk| clerk.tag == **tag))
            .map(|tag| Clerk::hire(Arc::clone(&self.tools.dictionaries), tag))
            .collect();
        for clerk in new {
            match clerk.wait(self.limits.load) {
                Ok(Finding::Opened(Err(problem))) => {
                    self.stopped.insert(clerk.tag, problem);
                }
                Ok(_) => have.push(clerk),
                Err(problem) => {
                    self.stopped.insert(clerk.tag, problem.to_owned());
                }
            }
        }
        have.sort_by_key(|clerk| wanted.iter().position(|tag| *tag == clerk.tag));
        self.open = Some(have);
    }

    /// Gives up the clerks that did not answer.
    fn dismiss(&mut self, failed: Vec<(String, &'static str)>) {
        for (tag, problem) in failed {
            if let Some(open) = &mut self.open {
                open.retain(|clerk| clerk.tag != tag);
            }
            self.stopped.insert(tag, problem.to_owned());
        }
    }

    /// Whether each word is right as it stands.
    fn look_up(&mut self, wanted: HashSet<String>) -> HashMap<String, bool> {
        let limit = self.limits.check;
        self.clerks();
        let mut known = HashMap::new();
        let mut open: Vec<(Script, String)> = Vec::new();
        for word in wanted {
            let script = Script::of_word(&word);
            let covered = script.filter(|script| self.clerks().iter().any(|clerk| clerk.script == *script));
            match covered {
                Some(script) if !self.is_accepted(&word) => open.push((script, word)),
                // Nobody here reads this alphabet: nothing to say.
                _ => {
                    known.insert(word, true);
                }
            }
        }
        let mut failed = Vec::new();
        for clerk in self.open.iter().flatten() {
            let (mine, rest): (Vec<_>, Vec<_>) = open.into_iter().partition(|(script, _)| *script == clerk.script);
            open = rest;
            let mut works = true;
            for batch in mine.chunks(BATCH) {
                let words: Vec<String> = batch.iter().map(|(_, word)| word.clone()).collect();
                let finding = if works {
                    clerk.ask(Question::Check(words));
                    clerk.wait(limit)
                } else {
                    Ok(Finding::Accepts(Vec::new()))
                };
                let accepts = match finding {
                    Ok(Finding::Accepts(accepts)) => accepts,
                    Ok(_) => Vec::new(),
                    Err(problem) => {
                        failed.push((clerk.tag.clone(), problem));
                        works = false;
                        Vec::new()
                    }
                };
                for (index, (script, word)) in batch.iter().enumerate() {
                    if accepts.get(index) == Some(&true) {
                        known.insert(word.clone(), true);
                    } else {
                        // The next language of this alphabet may know it.
                        open.push((*script, word.clone()));
                    }
                }
            }
        }
        self.dismiss(failed);
        for (script, word) in open {
            // Not judged when the only dictionary that could was given up.
            let right = !self.open.iter().flatten().any(|clerk| clerk.script == script);
            known.insert(word, right);
        }
        known
    }

    fn check(&mut self, words: Vec<String>) -> Vec<Judged> {
        let mut wanted = HashSet::new();
        for word in &words {
            wanted.insert(plain(word));
            wanted.extend(words::parts(word).into_iter().map(|part| plain(&word[part])));
        }
        let known = self.look_up(wanted);
        let right = |word: &str| known.get(&plain(word)).copied().unwrap_or(true);
        let judge = |word: String| {
            let parts = words::parts(&word);
            // A hyphenated word may be in the dictionary itself (`по-русски`),
            // or be made of words that are.
            let whole = Script::of_word(&word).is_some() && right(&word);
            let wrong = if whole {
                Vec::new()
            } else if word.contains(words::is_hyphen) {
                parts.into_iter().filter(|part| !right(&word[part.clone()])).collect()
            } else if Script::of_word(&word).is_some() {
                std::iter::once(0..word.len()).collect()
            } else {
                Vec::new()
            };
            Judged { word, wrong }
        };
        words.into_iter().map(judge).collect()
    }

    fn suggest(&mut self, word: &str) -> Vec<String> {
        let limit = self.limits.suggest;
        let asked = plain(word);
        if asked.chars().count() > words::LONGEST {
            return Vec::new();
        }
        let script = Script::of_word(&asked);
        let mut failed = Vec::new();
        let mut lists = Vec::new();
        let clerks: Vec<&Clerk> = self.clerks().iter().filter(|clerk| Some(clerk.script) == script).collect();
        for clerk in &clerks {
            clerk.ask(Question::Suggest(asked.clone()));
        }
        for clerk in clerks {
            match clerk.wait(limit) {
                Ok(Finding::Suggests(words)) => lists.push(words),
                Ok(_) => {}
                Err(problem) => failed.push((clerk.tag.clone(), problem)),
            }
        }
        self.dismiss(failed);
        // The best of each language in turn.
        let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
        let curly = word.contains('\u{2019}');
        let mut out: Vec<String> = Vec::new();
        for suggestion in (0..longest).flat_map(|rank| lists.iter().filter_map(move |list| list.get(rank))) {
            let suggestion = if curly { suggestion.replace('\'', "\u{2019}") } else { suggestion.clone() };
            if suggestion != word && !out.contains(&suggestion) {
                out.push(suggestion);
            }
        }
        out.truncate(SUGGESTIONS);
        out
    }

    fn overview(&mut self) -> Overview {
        let installed = self.installed();
        let system = self.tools.languages.tags();
        let enabled = language::enabled(&installed, &system, &self.choices);
        // A package may have been installed since: the next question uses it.
        self.rearrange();
        self.accepted();
        let missing = language::missing(&installed, &system);
        Overview {
            missing: missing.iter().map(|tag| (language::language_name(tag), language::package_name(tag))).collect(),
            dictionaries: installed
                .into_iter()
                .map(|dictionary| DictionaryState {
                    name: language::dictionary_name(&dictionary.tag),
                    on: enabled.contains(&dictionary.tag),
                    problem: dictionary.problem.or_else(|| self.stopped.get(&dictionary.tag).cloned()),
                    tag: dictionary.tag,
                })
                .collect(),
            own_words: self.own_words,
        }
    }
}
