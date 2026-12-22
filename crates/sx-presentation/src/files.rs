//! Choosing a file to attach or a place to save one: an in-app file browser
//! as plain data. A front end draws [`FileBrowser::rows`] and sends the
//! usual movement and editing intents; no system dialog is needed, which a
//! terminal does not have and a hand-drawn window would have to borrow.
//!
//! The folders themselves are read through [`Folders`], so the model is
//! tested on a made-up tree and never touches the disk in tests.

use std::path::{Path, PathBuf};

use sx_domain::MessageId;

use crate::format::size_label;
use crate::text::{TextEdit, TextInput};

/// Preference keys under which the last used folders are remembered.
pub const PREF_ATTACH_DIR: &str = "files.attach_dir";
pub const PREF_SAVE_DIR: &str = "files.save_dir";
pub const PREF_SHOW_HIDDEN: &str = "files.show_hidden";

/// One entry of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub is_dir: bool,
    /// Size in bytes; 0 for folders.
    pub size: u64,
}

/// Reading folders. The program uses [`LocalFolders`]; tests use a fake.
pub trait Folders: Send + Sync {
    /// The entries of a folder, in any order. The error is text for the user.
    fn list(&self, dir: &Path) -> Result<Vec<FolderEntry>, String>;
    /// The user's home folder.
    fn home(&self) -> PathBuf;
    fn is_dir(&self, path: &Path) -> bool;
    fn is_file(&self, path: &Path) -> bool;
}

/// The folders of this computer.
#[derive(Debug, Default, Clone, Copy)]
pub struct LocalFolders;

impl Folders for LocalFolders {
    fn list(&self, dir: &Path) -> Result<Vec<FolderEntry>, String> {
        let entries = std::fs::read_dir(dir).map_err(|error| format!("{} cannot be read: {error}", dir.display()))?;
        Ok(entries
            .filter_map(std::result::Result::ok)
            .map(|entry| {
                // `metadata` follows links, so a link to a folder can be entered.
                let meta = std::fs::metadata(entry.path()).ok();
                let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
                FolderEntry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    is_dir,
                    size: if is_dir { 0 } else { meta.map_or(0, |m| m.len()) },
                }
            })
            .collect())
    }

    fn home(&self) -> PathBuf {
        std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

/// What the browser is open for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowsePurpose {
    /// Pick a file to send.
    Attach,
    /// Pick the folder (or an existing file to replace) for the file of a message.
    Save { message: MessageId, name: String },
}

/// What a row of the browser is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowseRowKind {
    /// "Save here": the open folder is the choice.
    SaveHere,
    /// `..`, the folder above.
    Parent,
    Folder,
    File,
}

/// One row, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowseRow {
    pub kind: BrowseRowKind,
    pub label: String,
    /// The size of a file, as people read it.
    pub detail: String,
    pub selected: bool,
}

/// What activating a row decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chosen {
    /// Attach this file.
    File(PathBuf),
    /// Save the message's file at this path.
    SaveTo { message: MessageId, path: PathBuf },
}

/// The file browser: a folder, its entries, a filter typed by the user and
/// the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBrowser {
    pub purpose: BrowsePurpose,
    /// The folder shown.
    pub dir: PathBuf,
    /// Its entries: folders first, then files, each by name.
    entries: Vec<FolderEntry>,
    /// What the user typed to narrow the entries.
    pub filter: TextInput,
    pub show_hidden: bool,
    /// Index into [`FileBrowser::rows`].
    pub selected: usize,
    /// Why the folder could not be read, when it could not.
    pub error: Option<String>,
}

impl FileBrowser {
    /// Opens the browser in `start`, or in the home folder when `start`
    /// cannot be read (it was remembered and is gone, say).
    pub fn open(purpose: BrowsePurpose, start: &Path, show_hidden: bool, folders: &dyn Folders) -> Self {
        let mut browser = Self {
            purpose,
            dir: PathBuf::new(),
            entries: Vec::new(),
            filter: TextInput::new(),
            show_hidden,
            selected: 0,
            error: None,
        };
        let start = if folders.is_dir(start) { start.to_owned() } else { folders.home() };
        browser.enter(&start, folders);
        browser
    }

    pub fn title(&self) -> String {
        match &self.purpose {
            BrowsePurpose::Attach => "Attach a file".to_owned(),
            BrowsePurpose::Save { name, .. } => format!("Save {name}"),
        }
    }

    fn special_rows(&self) -> usize {
        usize::from(matches!(self.purpose, BrowsePurpose::Save { .. })) + usize::from(self.dir.parent().is_some())
    }

    fn visible(&self) -> impl Iterator<Item = &FolderEntry> {
        let query = self.filter.text().trim().to_lowercase();
        self.entries.iter().filter(move |entry| {
            (self.show_hidden || !entry.name.starts_with('.')) && (query.is_empty() || entry.name.to_lowercase().contains(&query))
        })
    }

    /// The rows as they should be drawn.
    pub fn rows(&self) -> Vec<BrowseRow> {
        let mut rows = Vec::new();
        let row = |kind, label: String, detail: String| BrowseRow { kind, label, detail, selected: false };
        if let BrowsePurpose::Save { name, .. } = &self.purpose {
            rows.push(row(BrowseRowKind::SaveHere, format!("Save here as {name}"), String::new()));
        }
        if self.dir.parent().is_some() {
            rows.push(row(BrowseRowKind::Parent, "..".to_owned(), "folder above".to_owned()));
        }
        for entry in self.visible() {
            rows.push(if entry.is_dir {
                row(BrowseRowKind::Folder, format!("{}/", entry.name), String::new())
            } else {
                row(BrowseRowKind::File, entry.name.clone(), size_label(entry.size))
            });
        }
        let selected = self.selected.min(rows.len().saturating_sub(1));
        if let Some(row) = rows.get_mut(selected) {
            row.selected = true;
        }
        rows
    }

    /// How many entries the filter and the hidden-files setting leave out.
    pub fn hidden_count(&self) -> usize {
        self.entries.len() - self.visible().count()
    }

    /// Shows another folder. On failure the browser stays where it is and says why.
    pub fn enter(&mut self, dir: &Path, folders: &dyn Folders) {
        match folders.list(dir) {
            Ok(mut entries) => {
                entries.sort_by(|a, b| {
                    b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name))
                });
                let came_from = self.dir.strip_prefix(dir).ok().and_then(|rest| rest.components().next()).map(|c| c.as_os_str().to_string_lossy().into_owned());
                self.dir = dir.to_owned();
                self.entries = entries;
                self.filter = TextInput::new();
                self.error = None;
                // Coming back up, the cursor is on the folder just left;
                // going down, on the first thing that can be chosen.
                let specials = self.special_rows();
                let back = came_from.and_then(|name| self.visible().position(|entry| entry.name == name));
                self.selected = match (&self.purpose, back) {
                    (_, Some(index)) => specials + index,
                    (BrowsePurpose::Save { .. }, None) => 0,
                    (BrowsePurpose::Attach, None) => if self.visible().next().is_some() { specials } else { 0 },
                };
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// Goes to the folder above.
    pub fn parent(&mut self, folders: &dyn Folders) {
        if let Some(parent) = self.dir.parent().map(Path::to_owned) {
            self.enter(&parent, folders);
        }
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.selected = self.selected.min(self.rows().len().saturating_sub(1));
    }

    /// Moves the cursor by `delta` rows, stopping at the ends.
    pub fn move_by(&mut self, delta: isize) {
        let last = self.rows().len().saturating_sub(1);
        self.selected = self.selected.min(last).saturating_add_signed(delta).min(last);
    }

    pub fn move_to_end(&mut self, last: bool) {
        self.selected = if last { self.rows().len().saturating_sub(1) } else { 0 };
    }

    /// Edits the filter; the cursor goes to the first entry that still shows.
    pub fn edit(&mut self, edit: &TextEdit) {
        if self.filter.apply(edit) {
            let specials = self.special_rows();
            let narrowed = !self.filter.text().trim().is_empty() && self.visible().next().is_some();
            self.selected = if narrowed || matches!(self.purpose, BrowsePurpose::Attach) && self.visible().next().is_some() { specials } else { 0 };
        }
    }

    /// The selected row's kind.
    pub fn selected_kind(&self) -> Option<BrowseRowKind> {
        self.rows().iter().find(|row| row.selected).map(|row| row.kind)
    }

    /// Enter on the selected row: a folder opens, a file (or "save here") is the choice.
    pub fn activate(&mut self, folders: &dyn Folders) -> Option<Chosen> {
        let specials = self.special_rows();
        let selected = self.selected.min(self.rows().len().saturating_sub(1));
        let kind = self.selected_kind()?;
        match kind {
            BrowseRowKind::Parent => {
                self.parent(folders);
                None
            }
            BrowseRowKind::SaveHere => match &self.purpose {
                BrowsePurpose::Save { message, name } => Some(Chosen::SaveTo { message: *message, path: self.dir.join(name) }),
                BrowsePurpose::Attach => None,
            },
            BrowseRowKind::Folder | BrowseRowKind::File => {
                let entry = self.visible().nth(selected - specials)?.clone();
                let path = self.dir.join(&entry.name);
                if entry.is_dir {
                    self.enter(&path, folders);
                    return None;
                }
                Some(match &self.purpose {
                    BrowsePurpose::Attach => Chosen::File(path),
                    // An existing file as the target: the caller asks before replacing it.
                    BrowsePurpose::Save { message, .. } => Chosen::SaveTo { message: *message, path },
                })
            }
        }
    }
}

#[cfg(test)]
mod testing {
    use super::*;
    use std::collections::BTreeMap;

    /// A made-up tree: folder path to its entries.
    #[derive(Debug, Default)]
    pub struct FakeFolders(pub BTreeMap<PathBuf, Vec<FolderEntry>>);

    impl FakeFolders {
        pub fn sample() -> Self {
            let file = |name: &str, size| FolderEntry { name: name.into(), is_dir: false, size };
            let dir = |name: &str| FolderEntry { name: name.into(), is_dir: true, size: 0 };
            let mut tree = BTreeMap::new();
            tree.insert("/".into(), vec![dir("home")]);
            tree.insert("/home".into(), vec![dir("u")]);
            tree.insert("/home/u".into(), vec![file("notes.txt", 120), dir("Pictures"), dir(".cache"), file(".profile", 20), dir("Downloads"), file("Zebra.pdf", 2048)]);
            tree.insert("/home/u/Pictures".into(), vec![file("cat.jpg", 300_000), file("dog.png", 1_500_000)]);
            tree.insert("/home/u/Downloads".into(), vec![file("a.pdf", 10)]);
            tree.insert("/home/u/.cache".into(), Vec::new());
            Self(tree)
        }
    }

    impl Folders for FakeFolders {
        fn list(&self, dir: &Path) -> Result<Vec<FolderEntry>, String> {
            self.0.get(dir).cloned().ok_or_else(|| format!("{} cannot be read", dir.display()))
        }

        fn home(&self) -> PathBuf {
            "/home/u".into()
        }

        fn is_dir(&self, path: &Path) -> bool {
            self.0.contains_key(path)
        }

        fn is_file(&self, path: &Path) -> bool {
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
                return false;
            };
            self.0.get(dir).is_some_and(|entries| entries.iter().any(|e| !e.is_dir && *e.name == *name))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::FakeFolders;
    use super::*;

    fn labels(browser: &FileBrowser) -> Vec<String> {
        browser.rows().into_iter().map(|row| row.label).collect()
    }

    #[test]
    fn folders_come_first_and_hidden_entries_only_on_request() {
        let folders = FakeFolders::sample();
        let mut browser = FileBrowser::open(BrowsePurpose::Attach, Path::new("/gone"), false, &folders);
        assert_eq!(browser.dir, PathBuf::from("/home/u"), "a folder that is gone falls back to home");
        assert_eq!(labels(&browser), ["..", "Downloads/", "Pictures/", "notes.txt", "Zebra.pdf"]);
        assert_eq!(browser.selected_kind(), Some(BrowseRowKind::Folder), "the cursor starts on the first entry");
        assert_eq!(browser.hidden_count(), 2);
        browser.toggle_hidden();
        assert_eq!(labels(&browser), ["..", ".cache/", "Downloads/", "Pictures/", ".profile", "notes.txt", "Zebra.pdf"]);
        assert_eq!(browser.rows()[5].detail, "120 B");
    }

    #[test]
    fn typing_narrows_and_enter_walks_into_folders_and_picks_a_file() {
        let folders = FakeFolders::sample();
        let mut browser = FileBrowser::open(BrowsePurpose::Attach, Path::new("/home/u"), false, &folders);
        browser.edit(&TextEdit::Insert("pic".into()));
        assert_eq!(labels(&browser), ["..", "Pictures/"]);
        assert_eq!(browser.activate(&folders), None);
        assert_eq!(browser.dir, PathBuf::from("/home/u/Pictures"));
        assert!(browser.filter.is_empty(), "the filter belongs to the folder it was typed in");
        browser.move_by(1);
        assert_eq!(browser.activate(&folders), Some(Chosen::File("/home/u/Pictures/dog.png".into())));
        // Up again: the cursor is on the folder that was left.
        browser.parent(&folders);
        let rows = browser.rows();
        assert_eq!(rows.iter().find(|row| row.selected).map(|row| row.label.as_str()), Some("Pictures/"));
        browser.move_to_end(false);
        assert_eq!(browser.activate(&folders), None, ".. goes up");
        assert_eq!(browser.dir, PathBuf::from("/home"));
        browser.parent(&folders);
        browser.parent(&folders);
        assert_eq!((browser.dir.clone(), labels(&browser)), (PathBuf::from("/"), vec!["home/".to_owned()]), "the root has no ..");
    }

    #[test]
    fn saving_offers_the_open_folder_first() {
        let folders = FakeFolders::sample();
        let purpose = BrowsePurpose::Save { message: MessageId(7), name: "report.pdf".into() };
        let mut browser = FileBrowser::open(purpose, Path::new("/home/u/Downloads"), false, &folders);
        assert_eq!(labels(&browser), ["Save here as report.pdf", "..", "a.pdf"]);
        assert_eq!(
            browser.activate(&folders),
            Some(Chosen::SaveTo { message: MessageId(7), path: "/home/u/Downloads/report.pdf".into() })
        );
        browser.move_to_end(true);
        assert_eq!(
            browser.activate(&folders),
            Some(Chosen::SaveTo { message: MessageId(7), path: "/home/u/Downloads/a.pdf".into() }),
            "an existing file can be the target"
        );
    }

    #[test]
    fn a_folder_that_cannot_be_read_keeps_the_browser_where_it_is() {
        let folders = FakeFolders::sample();
        let mut browser = FileBrowser::open(BrowsePurpose::Attach, Path::new("/home/u"), false, &folders);
        browser.enter(Path::new("/secret"), &folders);
        assert_eq!(browser.dir, PathBuf::from("/home/u"));
        assert!(browser.error.as_deref().is_some_and(|error| error.contains("/secret")));
        browser.move_by(100);
        assert_eq!(browser.selected, 4);
        browser.move_by(-100);
        assert_eq!(browser.selected, 0);
    }
}

/// Reads the files of messages for showing them in the program (a picture
/// full size, or scaled into its bubble). Cheap to clone and usable from any
/// thread, so a front end can read and decode away from its window's thread.
///
/// An encrypted file is decrypted in memory: nothing is written to disk.
#[derive(Clone)]
pub struct FileReader {
    pub(crate) app: std::sync::Arc<sx_application::App>,
}

impl std::fmt::Debug for FileReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileReader")
    }
}

impl FileReader {
    /// The file's bytes; `None` when it is not here or cannot be read.
    pub fn read(&self, file: &sx_domain::FileTransfer) -> Option<Vec<u8>> {
        self.app.queries().file_bytes(file).ok().filter(|bytes| !bytes.is_empty())
    }
}
