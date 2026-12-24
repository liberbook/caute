//! Languages and alphabets: what a language tag means, which script a word
//! is written in, and which of the installed dictionaries are used.

use std::collections::BTreeMap;

use crate::ports::InstalledDictionary;

/// The alphabets that tell languages apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Script {
    Latin,
    Cyrillic,
    Greek,
    Hebrew,
    Arabic,
    Armenian,
    Georgian,
    Devanagari,
    Hangul,
    /// Any other; never matched with a dictionary's language.
    Other,
}

impl Script {
    /// The script of a letter.
    pub fn of_letter(ch: char) -> Self {
        match ch as u32 {
            0x41..=0x5A | 0x61..=0x7A | 0xAA | 0xBA | 0xC0..=0x24F | 0x250..=0x2AF | 0x1E00..=0x1EFF => Self::Latin,
            0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Self::Cyrillic,
            0x370..=0x3FF | 0x1F00..=0x1FFF => Self::Greek,
            0x591..=0x5F4 => Self::Hebrew,
            0x600..=0x6FF | 0x750..=0x77F | 0x8A0..=0x8FF => Self::Arabic,
            0x530..=0x58F => Self::Armenian,
            0x10A0..=0x10FF | 0x1C90..=0x1CBF => Self::Georgian,
            0x900..=0x97F => Self::Devanagari,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7A3 => Self::Hangul,
            _ => Self::Other,
        }
    }

    /// The one script a word is written in; `None` for a mix or no letters.
    pub fn of_word(word: &str) -> Option<Self> {
        let mut letters = word.chars().filter(|ch| ch.is_alphabetic()).map(Self::of_letter);
        let first = letters.next()?;
        letters.all(|script| script == first).then_some(first)
    }

    /// The script a language is written in.
    pub fn of_language(tag: &str) -> Self {
        if tag.contains("Latn") || tag.contains("latin") {
            return Self::Latin;
        }
        match language_of(tag).as_str() {
            "ru" | "uk" | "be" | "bg" | "mk" | "sr" | "mn" | "kk" | "ky" | "tg" | "tt" | "ba" | "cv" | "os" | "sah" => Self::Cyrillic,
            "el" => Self::Greek,
            "he" | "yi" => Self::Hebrew,
            "ar" | "fa" | "ur" | "ug" | "ckb" => Self::Arabic,
            "hy" => Self::Armenian,
            "ka" => Self::Georgian,
            "hi" | "mr" | "ne" | "sa" => Self::Devanagari,
            "ko" => Self::Hangul,
            "am" | "bn" | "dz" | "gu" | "ja" | "km" | "kn" | "lo" | "ml" | "my" | "or" | "pa" | "si" | "ta" | "te" | "th" | "zh" => Self::Other,
            _ => Self::Latin,
        }
    }
}

/// The language part of a tag, in lower case: `en` of `en_US.UTF-8`.
pub fn language_of(tag: &str) -> String {
    tag.split(['_', '-', '.', '@']).next().unwrap_or_default().to_ascii_lowercase()
}

/// The country part of a tag, in upper case: `US` of `en_US.UTF-8`.
fn region_of(tag: &str) -> Option<String> {
    let tag = tag.split(['.', '@']).next().unwrap_or_default();
    tag.split(['_', '-']).skip(1).find(|part| part.len() == 2 && part.chars().all(|ch| ch.is_ascii_alphabetic())).map(str::to_ascii_uppercase)
}

/// Language codes with their English names.
const NAMES: &[(&str, &str)] = &[
    ("af", "Afrikaans"), ("ar", "Arabic"), ("be", "Belarusian"), ("bg", "Bulgarian"), ("br", "Breton"), ("bs", "Bosnian"),
    ("ca", "Catalan"), ("cs", "Czech"), ("cy", "Welsh"), ("da", "Danish"), ("de", "German"), ("el", "Greek"),
    ("en", "English"), ("eo", "Esperanto"), ("es", "Spanish"), ("et", "Estonian"), ("eu", "Basque"), ("fa", "Persian"),
    ("fi", "Finnish"), ("fo", "Faroese"), ("fr", "French"), ("ga", "Irish"), ("gd", "Scottish Gaelic"), ("gl", "Galician"),
    ("he", "Hebrew"), ("hi", "Hindi"), ("hr", "Croatian"), ("hu", "Hungarian"), ("hy", "Armenian"), ("id", "Indonesian"),
    ("is", "Icelandic"), ("it", "Italian"), ("ka", "Georgian"), ("kk", "Kazakh"), ("ko", "Korean"), ("la", "Latin"),
    ("lt", "Lithuanian"), ("lv", "Latvian"), ("mk", "Macedonian"), ("mn", "Mongolian"), ("nb", "Norwegian Bokmål"),
    ("nl", "Dutch"), ("nn", "Norwegian Nynorsk"), ("no", "Norwegian"), ("oc", "Occitan"), ("pl", "Polish"),
    ("pt", "Portuguese"), ("ro", "Romanian"), ("ru", "Russian"), ("sk", "Slovak"), ("sl", "Slovenian"), ("sq", "Albanian"),
    ("sr", "Serbian"), ("sv", "Swedish"), ("tr", "Turkish"), ("uk", "Ukrainian"), ("ur", "Urdu"), ("vi", "Vietnamese"),
];

/// The English name of a tag's language, or its code when it is not known.
pub fn language_name(tag: &str) -> String {
    let language = language_of(tag);
    NAMES.iter().find(|(code, _)| *code == language).map_or(language, |(_, name)| (*name).to_owned())
}

/// How the settings call a dictionary: `English (US)`.
pub fn dictionary_name(tag: &str) -> String {
    match tag.split_once(['_', '-']) {
        Some((_, rest)) if !rest.is_empty() => format!("{} ({rest})", language_name(tag)),
        _ => language_name(tag),
    }
}

/// The package that usually holds a language's dictionary. Names differ a
/// little between distributions; this is the common pattern.
pub fn package_name(tag: &str) -> String {
    match (language_of(tag).as_str(), region_of(tag)) {
        // These languages come in one package per country.
        (language @ ("en" | "pt"), Some(region)) => format!("hunspell-{language}_{}", region.to_ascii_lowercase()),
        (language, _) => format!("hunspell-{language}"),
    }
}

/// What the user switched on or off by hand, by dictionary tag. A
/// dictionary not named here follows the system's languages, so a language
/// installed or a keyboard layout added later is picked up by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageChoices(BTreeMap<String, bool>);

impl LanguageChoices {
    /// Reads the stored form: `+it_IT,-ru_RU`. Anything else is left out.
    pub fn parse(text: &str) -> Self {
        let choice = |word: &str| {
            let word = word.trim();
            let on = word.starts_with('+');
            let tag = word.strip_prefix(['+', '-'])?;
            (!tag.is_empty()).then(|| (tag.to_owned(), on))
        };
        Self(text.split(',').filter_map(choice).collect())
    }

    /// The stored form.
    pub fn to_text(&self) -> String {
        let words: Vec<String> = self.0.iter().map(|(tag, on)| format!("{}{tag}", if *on { '+' } else { '-' })).collect();
        words.join(",")
    }

    pub fn set(&mut self, tag: &str, on: bool) {
        self.0.insert(tag.to_owned(), on);
    }

    pub fn get(&self, tag: &str) -> Option<bool> {
        self.0.get(tag).copied()
    }
}

/// The installed dictionary that serves a wanted language: the same
/// country, else the language's own (`de_DE` for `de`), else its first.
fn serving<'a>(wanted: &str, installed: &'a [InstalledDictionary]) -> Option<&'a InstalledDictionary> {
    let language = language_of(wanted);
    let same: Vec<&InstalledDictionary> = installed.iter().filter(|d| d.problem.is_none() && language_of(&d.tag) == language).collect();
    let region = region_of(wanted);
    let own = language.to_ascii_uppercase();
    let find = |region: &str| same.iter().find(|d| region_of(&d.tag).as_deref() == Some(region)).copied();
    region.and_then(|region| find(&region)).or_else(|| find(&own)).or_else(|| same.first().copied())
}

/// The dictionaries to check with, in the order their suggestions are
/// shown: the system's languages first, then what was switched on by hand.
pub fn enabled(installed: &[InstalledDictionary], system: &[String], choices: &LanguageChoices) -> Vec<String> {
    let by_system = system.iter().filter_map(|tag| serving(tag, installed)).filter(|d| choices.get(&d.tag) != Some(false));
    let by_hand = installed.iter().filter(|d| d.problem.is_none() && choices.get(&d.tag) == Some(true));
    let mut tags: Vec<String> = Vec::new();
    for dictionary in by_system.chain(by_hand) {
        if !tags.contains(&dictionary.tag) {
            tags.push(dictionary.tag.clone());
        }
    }
    tags
}

/// The system's languages no usable dictionary is installed for, each once.
pub fn missing(installed: &[InstalledDictionary], system: &[String]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in system {
        let known = tags.iter().any(|other| language_of(other) == language_of(tag));
        if !known && serving(tag, installed).is_none() {
            tags.push(tag.clone());
        }
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(tags: &[&str]) -> Vec<InstalledDictionary> {
        tags.iter().map(|tag| InstalledDictionary { tag: (*tag).to_owned(), problem: None }).collect()
    }

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|tag| (*tag).to_owned()).collect()
    }

    #[test]
    fn a_word_has_one_script_or_none() {
        assert_eq!(Script::of_word("don't"), Some(Script::Latin));
        assert_eq!(Script::of_word("città"), Some(Script::Latin));
        assert_eq!(Script::of_word("ёлка"), Some(Script::Cyrillic));
        assert_eq!(Script::of_word("λόγος"), Some(Script::Greek));
        assert_eq!(Script::of_word("приvет"), None, "a mix");
        assert_eq!(Script::of_word("'-"), None);
        assert_eq!(Script::of_word("漢字"), Some(Script::Other));
    }

    #[test]
    fn languages_have_scripts_names_and_packages() {
        assert_eq!(Script::of_language("ru_RU"), Script::Cyrillic);
        assert_eq!(Script::of_language("sr"), Script::Cyrillic);
        assert_eq!(Script::of_language("sr-Latn"), Script::Latin);
        assert_eq!(Script::of_language("it_IT"), Script::Latin);
        assert_eq!(Script::of_language("ja"), Script::Other);
        assert_eq!(dictionary_name("en_US"), "English (US)");
        assert_eq!(dictionary_name("ca_ES-valencia"), "Catalan (ES-valencia)");
        assert_eq!(dictionary_name("xx"), "xx");
        assert_eq!(package_name("it_IT"), "hunspell-it");
        assert_eq!(package_name("en_GB.UTF-8"), "hunspell-en_gb");
    }

    #[test]
    fn the_systems_languages_are_used_without_any_setup() {
        let there = installed(&["en_US", "it_IT", "ru_RU"]);
        let none = LanguageChoices::default();
        assert_eq!(enabled(&there, &tags(&["en_US.utf8", "en_US", "ru"]), &none), ["en_US", "ru_RU"]);
        assert_eq!(enabled(&there, &tags(&["en_GB"]), &none), ["en_US"], "another country's is better than none");
        assert!(enabled(&there, &[], &none).is_empty());
        let german = installed(&["de_AT", "de_CH", "de_DE"]);
        assert_eq!(enabled(&german, &tags(&["de"]), &none), ["de_DE"]);
        assert_eq!(enabled(&german, &tags(&["de_CH"]), &none), ["de_CH"]);
    }

    #[test]
    fn choices_by_hand_win_and_are_kept_as_text() {
        let there = installed(&["en_US", "it_IT", "ru_RU"]);
        let mut choices = LanguageChoices::default();
        choices.set("it_IT", true);
        choices.set("ru_RU", false);
        assert_eq!(choices.to_text(), "+it_IT,-ru_RU");
        assert_eq!(LanguageChoices::parse(&choices.to_text()), choices);
        assert_eq!(enabled(&there, &tags(&["ru_RU", "en_US"]), &choices), ["en_US", "it_IT"]);
        assert_eq!(LanguageChoices::parse(" ,nonsense,+, +fr "), LanguageChoices::parse("+fr"));
    }

    #[test]
    fn an_unusable_dictionary_is_not_used_and_counts_as_missing() {
        let mut there = installed(&["en_US", "hu_HU"]);
        there[1].problem = Some("strange encoding".to_owned());
        let system = tags(&["hu_HU", "it", "it_CH", "en_US"]);
        assert_eq!(enabled(&there, &system, &LanguageChoices::parse("+hu_HU")), ["en_US"]);
        assert_eq!(missing(&there, &system), ["hu_HU", "it"], "each language once");
    }
}
