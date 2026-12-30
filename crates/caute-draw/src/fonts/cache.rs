use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::locate::{FontFile, FontLocator, FontQuery, FontSource};

/// Cached answers older than this are asked again.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A [`FontLocator`] that remembers another locator's answers on disk.
///
/// Asking fontconfig costs a process launch (~20 ms) per query, and a
/// window needs several faces before it can show its first frame, so
/// lookups dominate start-up time. This decorator answers from a small
/// text file instead; the wrapped locator is consulted only for queries
/// not seen before.
///
/// The cache is discarded when it could be stale: after [`MAX_AGE`], or as
/// soon as any of the `watched` paths (font directories, fontconfig
/// settings) has changed since the cache was written. An entry whose font
/// file has disappeared is ignored.
#[derive(Debug)]
pub struct CachedLocator<L> {
    inner: L,
    path: PathBuf,
    entries: RefCell<HashMap<String, FontFile>>,
}

impl<L: FontLocator> CachedLocator<L> {
    /// Wrap `inner`, keeping answers in the file `path`.
    pub fn new(inner: L, path: impl Into<PathBuf>, watched: &[PathBuf]) -> Self {
        let path = path.into();
        let entries = if is_fresh(&path, watched) { load(&path) } else { HashMap::new() };
        Self { inner, path, entries: RefCell::new(entries) }
    }

    fn save(&self) {
        let mut out = String::new();
        for (key, file) in self.entries.borrow().iter() {
            if let Some(path) = file.path.to_str().filter(|p| !p.contains(['\t', '\n'])) {
                out.push_str(&format!("{key}\t{}\t{path}\n", file.index));
            }
        }
        // Best effort: without a writable cache start-up is merely slower.
        if let Some(dir) = self.path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let temporary = self.path.with_extension("tmp");
        if fs::write(&temporary, out).is_ok() {
            let _ = fs::rename(&temporary, &self.path);
        }
    }
}

impl<L: FontLocator> FontLocator for CachedLocator<L> {
    fn locate(&self, query: &FontQuery<'_>) -> Option<FontSource> {
        let key = cache_key(query);
        if let Some(file) = self.entries.borrow().get(&key) {
            if file.path.is_file() {
                return Some(FontSource::File(file.clone()));
            }
        }
        let source = self.inner.locate(query)?;
        // Only files are worth remembering: an embedded font costs
        // nothing to find again.
        if let FontSource::File(file) = &source {
            self.entries.borrow_mut().insert(key, file.clone());
            self.save();
        }
        Some(source)
    }
}

fn cache_key(query: &FontQuery<'_>) -> String {
    let family: String = query.family.chars().filter(|c| !c.is_control()).collect();
    let covering = query.covering.map_or(String::new(), |ch| format!("{:x}", ch as u32));
    format!("{family}\t{}\t{}\t{covering}", u8::from(query.bold), u8::from(query.italic))
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// The cache is usable if it exists, is not too old and nothing it
/// depends on has changed since it was written.
fn is_fresh(cache: &Path, watched: &[PathBuf]) -> bool {
    let Some(written) = modified(cache) else {
        return false;
    };
    let young = written.elapsed().is_ok_and(|age| age < MAX_AGE);
    young && watched.iter().all(|path| modified(path).is_none_or(|changed| changed <= written))
}

fn load(path: &Path) -> HashMap<String, FontFile> {
    let Ok(text) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    text.lines()
        .filter_map(|line| {
            // key (4 fields), index, path
            let (rest, file) = line.rsplit_once('\t')?;
            let (key, index) = rest.rsplit_once('\t')?;
            Some((key.to_owned(), FontFile { path: PathBuf::from(file), index: index.parse().ok()? }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Answers every query with this test's own file and counts the calls.
    struct Counting<'a> {
        calls: &'a Cell<u32>,
        answer: PathBuf,
    }

    impl FontLocator for Counting<'_> {
        fn locate(&self, query: &FontQuery<'_>) -> Option<FontSource> {
            self.calls.set(self.calls.get() + 1);
            let file = FontFile { path: self.answer.clone(), index: u32::from(query.bold) };
            (query.family != "missing").then_some(FontSource::File(file))
        }
    }

    #[test]
    fn answers_repeat_queries_from_disk() {
        let dir = std::env::temp_dir().join(format!("caute-draw-font-cache-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let font = dir.join("font.ttf");
        fs::write(&font, b"not really a font").unwrap();
        let cache = dir.join("cache/fonts.tsv");
        let calls = Cell::new(0);
        let locator = || CachedLocator::new(Counting { calls: &calls, answer: font.clone() }, &cache, &[]);
        let query = |family, bold| FontQuery { family, bold, italic: false, covering: None };

        let first = locator();
        assert_eq!(first.locate(&query("serif", false)).unwrap().file().unwrap().index, 0);
        assert_eq!(first.locate(&query("serif", true)).unwrap().file().unwrap().index, 1);
        assert_eq!(first.locate(&query("serif", true)).unwrap().file().unwrap().index, 1);
        assert_eq!(calls.get(), 2, "the repeated query was answered from memory");
        assert!(first.locate(&query("missing", false)).is_none());
        assert!(first.locate(&query("missing", false)).is_none());
        assert_eq!(calls.get(), 4, "failures are not cached");

        // A new process (a new locator) finds the answers on disk.
        let second = locator();
        assert_eq!(second.locate(&query("serif", true)).unwrap().file().unwrap().index, 1);
        let other = FontQuery { covering: Some('字'), ..query("serif", true) };
        second.locate(&other).unwrap();
        assert_eq!(calls.get(), 5, "only the query not seen before reached fontconfig");

        // A watched path that changed after the cache was written, or a
        // font file that vanished, sends queries to the real locator again.
        let future = SystemTime::now() + Duration::from_secs(60);
        fs::File::open(&dir).unwrap().set_modified(future).unwrap();
        let stale = CachedLocator::new(
            Counting { calls: &calls, answer: font.clone() },
            &cache,
            std::slice::from_ref(&dir),
        );
        stale.locate(&query("serif", false)).unwrap();
        assert_eq!(calls.get(), 6);

        fs::remove_file(&font).unwrap();
        let gone = locator();
        gone.locate(&query("serif", false));
        assert_eq!(calls.get(), 7);
        fs::remove_dir_all(&dir).unwrap();
    }
}
