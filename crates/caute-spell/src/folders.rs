//! The folders where a Linux system keeps its Hunspell dictionaries.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use caute_application::ports::{Dictionary, DictionarySource, InstalledDictionary};

use crate::{encoding, engine};

/// A dictionary file larger than this is not one (the largest known have
/// about 10 MB).
const LARGEST: u64 = 64 * 1024 * 1024;

/// The dictionaries installed on this system: pairs of `<language>.aff` and
/// `<language>.dic`.
#[derive(Debug, Clone)]
pub struct HunspellFolders {
    folders: Vec<PathBuf>,
}

/// A dictionary's two files.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pair {
    tag: String,
    aff: PathBuf,
    dic: PathBuf,
}

/// Whether a file is named like a language: `ru`, `en_US`, `sr-Latn-RS`.
fn is_language_tag(name: &str) -> bool {
    let code = name.split(['_', '-']).next().unwrap_or_default();
    (2..=3).contains(&code.len()) && code.chars().all(|ch| ch.is_ascii_lowercase()) && name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
}

/// How good a name is for a dictionary with several: `it_IT` is better than
/// `en_US-large`, and a file's own name better than a link's.
fn rank(tag: &str, is_link: bool) -> (bool, bool, usize) {
    let plain = tag.len() == 2 || (tag.len() == 5 && tag[3..].chars().all(|ch| ch.is_ascii_uppercase()));
    (!plain, is_link, tag.len())
}

impl HunspellFolders {
    /// These folders, in order; a language found twice is taken from the first.
    pub fn new(folders: impl IntoIterator<Item = PathBuf>) -> Self {
        Self { folders: folders.into_iter().collect() }
    }

    /// The system's folders: `hunspell` in each of `XDG_DATA_DIRS`, and the
    /// usual places whatever that says. The user's own data folder is left
    /// out: only what was installed on the system is read.
    pub fn of_system(env: &dyn Fn(&str) -> Option<String>) -> Self {
        let dirs = env("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
        let xdg = dirs.split(':').map(PathBuf::from).filter(|dir| dir.is_absolute()).map(|dir| dir.join("hunspell"));
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in xdg.chain(["/usr/share/hunspell".into(), "/usr/share/myspell/dicts".into()]) {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        Self { folders }
    }

    /// Every dictionary once, by tag. Links to the same file are one
    /// dictionary, under its best name.
    fn pairs(&self) -> Vec<Pair> {
        let mut by_file: BTreeMap<PathBuf, ((bool, bool, usize), Pair)> = BTreeMap::new();
        let mut tags: Vec<String> = Vec::new();
        for folder in &self.folders {
            let mut found = Vec::new();
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let aff = entry.path();
                let tag = match (aff.extension(), aff.file_stem().and_then(|stem| stem.to_str())) {
                    (Some(extension), Some(stem)) if extension == "aff" && is_language_tag(stem) => stem.to_owned(),
                    _ => continue,
                };
                let dic = aff.with_extension("dic");
                let Ok(file) = std::fs::canonicalize(&dic) else { continue };
                if !(file.is_file() && aff.is_file()) || tags.contains(&tag) {
                    continue;
                }
                let is_link = std::fs::symlink_metadata(&dic).is_ok_and(|meta| meta.is_symlink());
                found.push((file, rank(&tag, is_link), Pair { tag, aff, dic }));
            }
            for (file, rank, pair) in found {
                tags.push(pair.tag.clone());
                match by_file.get(&file) {
                    Some((other, _)) if *other <= rank => {}
                    _ => {
                        by_file.insert(file, (rank, pair));
                    }
                }
            }
        }
        let mut pairs: Vec<Pair> = by_file.into_values().map(|(_, pair)| pair).collect();
        pairs.sort_by(|a, b| a.tag.cmp(&b.tag));
        pairs
    }
}

/// Reads a file, but no more than a dictionary can have.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    let failed = |error: std::io::Error| format!("{} cannot be read: {error}.", path.display());
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(failed)?;
    file.take(LARGEST + 1).read_to_end(&mut bytes).map_err(failed)?;
    if bytes.len() as u64 > LARGEST {
        return Err(format!("{} is too large for a dictionary.", path.display()));
    }
    Ok(bytes)
}

/// The encoding, from the first lines of the `.aff` file.
fn declared_encoding(aff: &Path) -> Option<String> {
    let mut start = Vec::new();
    File::open(aff).ok()?.take(16 * 1024).read_to_end(&mut start).ok()?;
    Some(encoding::declared(&start))
}

impl DictionarySource for HunspellFolders {
    fn installed(&self) -> Vec<InstalledDictionary> {
        let describe = |pair: Pair| {
            let problem = match declared_encoding(&pair.aff) {
                None => Some("Its files cannot be read.".to_owned()),
                Some(set) if !encoding::is_known(&set) => Some(format!("Its text encoding, {set}, is not supported.")),
                Some(_) => None,
            };
            InstalledDictionary { tag: pair.tag, problem }
        };
        self.pairs().into_iter().map(describe).collect()
    }

    fn open(&self, tag: &str) -> Result<Box<dyn Dictionary>, String> {
        let pair = self.pairs().into_iter().find(|pair| pair.tag == tag).ok_or("It is not installed any more.")?;
        Ok(Box::new(engine::read(read(&pair.aff)?, read(&pair.dic)?)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_files_are_told_from_others() {
        for tag in ["ru", "en_US", "en_US-large", "ca_ES-valencia", "sr-Latn-RS", "ast_ES", "de_DE_frami"] {
            assert!(is_language_tag(tag), "{tag}");
        }
        for name in ["hyph_en_US", "README", "", "x", "../en", "en US"] {
            assert!(!is_language_tag(name), "{name}");
        }
    }

    #[test]
    fn the_systems_folders() {
        let folders = |dirs: Option<&str>| HunspellFolders::of_system(&|name| dirs.filter(|_| name == "XDG_DATA_DIRS").map(str::to_owned)).folders;
        let usual = ["/usr/local/share/hunspell", "/usr/share/hunspell", "/usr/share/myspell/dicts"].map(PathBuf::from);
        assert_eq!(folders(None), usual);
        assert_eq!(folders(Some("")), usual);
        let nix = ["/run/sw/share/hunspell", "/usr/share/hunspell", "/usr/share/myspell/dicts"].map(PathBuf::from);
        assert_eq!(folders(Some("/run/sw/share:relative")), nix);
    }
}
