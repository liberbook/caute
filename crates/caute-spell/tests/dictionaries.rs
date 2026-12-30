//! Finding and reading dictionaries: small ones written by the test, and
//! the system's real ones where they are installed.

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use caute_application::ports::{Dictionary, DictionarySource};
use caute_spell::HunspellFolders;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("caute-spell-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, aff: &[u8], dic: &[u8]) {
        std::fs::write(self.0.join(format!("{name}.aff")), aff).unwrap();
        std::fs::write(self.0.join(format!("{name}.dic")), dic).unwrap();
    }

    fn link(&self, name: &str, target: &str) {
        for end in ["aff", "dic"] {
            std::os::unix::fs::symlink(format!("{target}.{end}"), self.0.join(format!("{name}.{end}"))).unwrap();
        }
    }

    fn source(&self) -> HunspellFolders {
        HunspellFolders::new([self.0.clone()])
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const AFF: &[u8] = b"SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nSFX S Y 1\nSFX S 0 s .\n";

fn tags(source: &HunspellFolders) -> Vec<String> {
    source.installed().into_iter().map(|dictionary| dictionary.tag).collect()
}

#[test]
fn a_small_dictionary_is_found_read_and_asked() {
    let dir = Scratch::new("small");
    dir.write("en_US", AFF, "3\nhello\nword/S\nisn't\n".as_bytes());
    let dictionary = dir.source().open("en_US").unwrap();
    assert!(["hello", "Hello", "words", "isn't"].iter().all(|word| dictionary.accepts(word)));
    assert!(!dictionary.accepts("helo") && !dictionary.accepts("hellos"));
    assert_eq!(dictionary.suggest("helo").first().map(String::as_str), Some("hello"));
}

#[test]
fn links_to_one_dictionary_are_one_entry_with_the_best_name() {
    let dir = Scratch::new("links");
    dir.write("en_US-large", AFF, b"1\nhello\n");
    dir.link("en_US", "en_US-large");
    dir.write("it_IT", AFF, b"1\nciao\n");
    dir.link("it_CH", "it_IT");
    dir.write("hyph_en_US", b"", b"");
    std::fs::write(dir.0.join("fr_FR.aff"), AFF).unwrap();
    assert_eq!(tags(&dir.source()), ["en_US", "it_IT"], "no hyphenation, no half a dictionary");
    assert!(dir.source().open("en_US").unwrap().accepts("hello"));
    assert!(dir.source().open("fr_FR").is_err());
    let twice = HunspellFolders::new([dir.0.clone(), dir.0.join("."), dir.0.join("absent")]);
    assert_eq!(tags(&twice), ["en_US", "it_IT"]);
}

#[test]
fn older_encodings_are_read_and_unknown_ones_say_so() {
    let dir = Scratch::new("encodings");
    // Two flags above ASCII, which must stay two.
    dir.write("it_IT", b"SET ISO8859-1\nSFX \xE0 Y 1\nSFX \xE0 0 x .\nSFX \xE8 Y 1\nSFX \xE8 0 y .\n", b"2\ncitt\xE0\npane/\xE0\n");
    dir.write("ru_RU", b"SET KOI8-R\n", b"1\n\xD0\xD2\xC9\xD7\xC5\xD4\n");
    dir.write("hi_IN", b"SET ISCII-DEVANAGARI\n", b"1\nx\n");
    let source = dir.source();
    let italian = source.open("it_IT").unwrap();
    assert!(italian.accepts("città") && italian.accepts("panex") && !italian.accepts("paney"));
    assert!(source.open("ru_RU").unwrap().accepts("привет"));
    let problems: Vec<(String, bool)> = source.installed().into_iter().map(|d| (d.tag, d.problem.is_some())).collect();
    assert_eq!(problems, [("hi_IN".to_owned(), true), ("it_IT".to_owned(), false), ("ru_RU".to_owned(), false)]);
    assert!(source.open("hi_IN").err().unwrap().contains("ISCII-DEVANAGARI"));
}

#[test]
fn a_broken_dictionary_is_an_error_not_a_crash() {
    let dir = Scratch::new("broken");
    dir.write("en_US", b"SET UTF-8\nSFX S Y many\nSFX S\n", b"what\nis this\n");
    assert!(dir.source().open("en_US").err().unwrap().contains("cannot be read"));
}

// ------------------------------------------------ the system's dictionaries

/// The installed dictionary, or `None` (with a word about it) on a system
/// without it.
fn real(tag: &str) -> Option<Box<dyn Dictionary>> {
    if !Path::new("/usr/share/hunspell").join(format!("{tag}.dic")).exists() {
        eprintln!("skipped: no {tag} dictionary on this system");
        return None;
    }
    Some(HunspellFolders::of_system(&|_| None).open(tag).unwrap())
}

fn judge(tag: &str, right: &str, wrong: &str) {
    if let Some(dictionary) = real(tag) {
        let marked: Vec<&str> = right.split_whitespace().filter(|word| !dictionary.accepts(word)).collect();
        assert!(marked.is_empty(), "{tag} marks {marked:?}");
        let missed: Vec<&str> = wrong.split_whitespace().filter(|word| dictionary.accepts(word)).collect();
        assert!(missed.is_empty(), "{tag} misses {missed:?}");
    }
}

#[test]
fn real_english() {
    judge("en_US", "hello Hello isn't well-known Monday color I'm they're", "wrold teh recieve");
    if let Some(dictionary) = real("en_US") {
        assert!(dictionary.suggest("wrold").iter().take(5).any(|word| word == "world"));
    }
}

#[test]
fn real_italian() {
    judge("it_IT", "ciao città perché l'amico dell'acqua Roma", "perchè cita\u{300}a qvesto");
}

#[test]
fn real_russian() {
    judge("ru_RU", "привет Москва еще по-русски кто-то сегодня", "превет севодня");
    if let Some(dictionary) = real("ru_RU") {
        assert!(dictionary.suggest("превет").iter().take(5).any(|word| word == "привет"));
    }
}

/// Strange words neither crash the engine (a panic would end the whole
/// program) nor keep it busy.
#[test]
fn real_dictionaries_survive_strange_words() {
    let letters: Vec<char> = "aezèß'-.İıǅﬁ’йёЪщ ́0".chars().collect();
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let words: Vec<String> = (0..3000).map(|_| (0..=next(30)).map(|_| letters[next(letters.len())]).collect()).collect();
    let words = Arc::new(words);
    for tag in ["en_US", "it_IT", "ru_RU"] {
        let Some(dictionary) = real(tag) else { continue };
        let words = Arc::clone(&words);
        let (done, wait) = channel();
        std::thread::spawn(move || {
            let mut slowest = Duration::ZERO;
            for (index, word) in words.iter().enumerate() {
                let start = Instant::now();
                dictionary.accepts(word);
                slowest = slowest.max(start.elapsed());
                if index % 600 == 0 {
                    dictionary.suggest(word);
                }
            }
            let _ = done.send(slowest);
        });
        let slowest = wait.recv_timeout(Duration::from_secs(120)).expect("no crash and an end");
        assert!(slowest < Duration::from_secs(1), "{tag}: {slowest:?}");
    }
}
