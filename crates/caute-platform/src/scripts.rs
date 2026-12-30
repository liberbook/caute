//! The user's own scripts: the folder they are in and which files of it may
//! be run ([`ScriptDir`]), and running one ([`ScriptProcesses`]).
//!
//! What runs here runs with all the user's rights, so a file counts only
//! when nobody but the user and the administrator can have written it: it
//! and its folder belong to one of them and are not writable by others. A
//! link is judged by the file it leads to, and that file's folder.

mod run;

use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};

use caute_application::ports::{FolderState, Opener, ScriptFile, ScriptFolder, ScriptListing, ScriptProblem};
use caute_application::Result;

use crate::preferences::io_error;
use crate::SystemOpener;

pub use run::ScriptProcesses;

/// System calls the standard library does not offer, handed in by the
/// composition root (they need `unsafe`, which lives in one crate only).
#[derive(Debug, Clone, Copy)]
pub struct ProcessCalls {
    /// This process's user id.
    pub own_uid: fn() -> u32,
    /// Ends every process of the group this process id leads.
    pub kill_group: fn(u32) -> io::Result<()>,
    /// Waits for a child to end without taking its process id back.
    pub wait_exited: fn(u32) -> io::Result<()>,
}

/// The scripts folder. It is looked at when it is asked for, never watched.
#[derive(Debug, Clone)]
pub struct ScriptDir {
    folder: PathBuf,
    own_uid: fn() -> u32,
    opener: Option<SystemOpener>,
}

impl ScriptDir {
    /// Touches nothing yet.
    pub fn new(folder: PathBuf, calls: ProcessCalls) -> Self {
        Self { folder, own_uid: calls.own_uid, opener: None }
    }

    /// Shows the folder with this instead of the system's `xdg-open`.
    #[must_use]
    pub fn with_opener(mut self, opener: SystemOpener) -> Self {
        self.opener = Some(opener);
        self
    }

    fn state(&self) -> io::Result<FolderState> {
        let owner = (self.own_uid)();
        match check_folder(&self.folder, owner) {
            Ok(()) => {}
            Err(problem) if self.folder.symlink_metadata().is_ok() => return Ok(FolderState::Refused(problem)),
            Err(_) => return Ok(FolderState::Missing),
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&self.folder)? {
            let file = entry?.file_name();
            match check_file(&self.folder, &file, owner) {
                Checked::Usable => files.push(ScriptFile { file, problem: None }),
                Checked::Refused(problem) => files.push(ScriptFile { file, problem: Some(problem) }),
                Checked::NoFile => {}
            }
        }
        Ok(FolderState::Files(files))
    }
}

impl ScriptFolder for ScriptDir {
    fn list(&self) -> ScriptListing {
        let state = self.state().unwrap_or_else(|error| FolderState::Refused(ScriptProblem::Unreadable(error.to_string())));
        ScriptListing { folder: self.folder.clone(), state }
    }

    fn show(&self) -> Result<()> {
        // Folders above it are made with the usual rights; this one is the user's alone.
        if let Some(parent) = self.folder.parent() {
            std::fs::create_dir_all(parent).map_err(|error| io_error("create", parent, &error))?;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(&self.folder) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(io_error("create", &self.folder, &error)),
            _ => {}
        }
        let opener = self.opener.clone().unwrap_or_else(SystemOpener::detect);
        opener.with_allowed_folders(vec![self.folder.clone()]).open(&self.folder.to_string_lossy())
    }
}

/// What a name in the scripts folder is.
#[derive(Debug, PartialEq, Eq)]
enum Checked {
    Usable,
    Refused(ScriptProblem),
    /// A folder, a socket and the like: nothing to speak of.
    NoFile,
}

const WRITABLE_BY_OTHERS: u32 = 0o022;
const EXECUTABLE: u32 = 0o111;
/// In a folder with this bit (`/tmp`, the Nix store) others can add files
/// but not replace somebody else's.
const STICKY: u32 = 0o1000;

fn unreadable(error: &io::Error) -> ScriptProblem {
    ScriptProblem::Unreadable(error.to_string())
}

fn owned(meta: &std::fs::Metadata, owner: u32) -> std::result::Result<(), ScriptProblem> {
    if meta.uid() == owner || meta.uid() == 0 { Ok(()) } else { Err(ScriptProblem::NotYours) }
}

fn check_folder(folder: &Path, owner: u32) -> std::result::Result<(), ScriptProblem> {
    let meta = folder.metadata().map_err(|error| unreadable(&error))?;
    if !meta.is_dir() {
        return Err(ScriptProblem::Unreadable("It is not a folder.".to_owned()));
    }
    owned(&meta, owner)?;
    if meta.mode() & WRITABLE_BY_OTHERS != 0 { Err(ScriptProblem::WritableByOthers) } else { Ok(()) }
}

/// Judges one name of the folder (which was itself checked).
fn check_file(folder: &Path, file: &OsStr, owner: u32) -> Checked {
    // One plain name: not `..`, not a path.
    let mut parts = Path::new(file).components();
    if !matches!((parts.next(), parts.next()), (Some(Component::Normal(name)), None) if name == file) {
        return Checked::NoFile;
    }
    let path = folder.join(file);
    let meta = match path.metadata() {
        Ok(meta) => meta,
        Err(error) => return Checked::Refused(unreadable(&error)),
    };
    if !meta.is_file() {
        return Checked::NoFile;
    }
    if let Err(problem) = owned(&meta, owner) {
        return Checked::Refused(problem);
    }
    // Said first: a text file beside the scripts is no danger, whoever may write it.
    if meta.mode() & EXECUTABLE == 0 {
        return Checked::Refused(ScriptProblem::NotExecutable);
    }
    if meta.mode() & WRITABLE_BY_OTHERS != 0 {
        return Checked::Refused(ScriptProblem::WritableByOthers);
    }
    match check_link(&path, owner) {
        Ok(()) => Checked::Usable,
        Err(problem) => Checked::Refused(problem),
    }
}

/// The folder a link's file is in: who can write there can replace the file.
fn check_link(path: &Path, owner: u32) -> std::result::Result<(), ScriptProblem> {
    if !path.symlink_metadata().map_err(|error| unreadable(&error))?.is_symlink() {
        return Ok(());
    }
    let real = path.canonicalize().map_err(|error| unreadable(&error))?;
    let meta = real.parent().unwrap_or(Path::new("/")).metadata().map_err(|error| unreadable(&error))?;
    owned(&meta, owner)?;
    if meta.mode() & WRITABLE_BY_OTHERS != 0 && meta.mode() & STICKY == 0 {
        return Err(ScriptProblem::WritableByOthers);
    }
    Ok(())
}

/// The path to run, when the folder and the file pass now. The error is
/// text for the user.
fn runnable(folder: &Path, file: &OsStr, owner: u32) -> std::result::Result<PathBuf, String> {
    check_folder(folder, owner).map_err(|problem| format!("the scripts folder cannot be used: {}", in_words(&problem)))?;
    match check_file(folder, file, owner) {
        Checked::Usable => Ok(folder.join(file)),
        Checked::Refused(problem) => Err(in_words(&problem)),
        Checked::NoFile => Err("it is no file any more".to_owned()),
    }
}

fn in_words(problem: &ScriptProblem) -> String {
    match problem {
        ScriptProblem::NotExecutable => "it is not executable".to_owned(),
        ScriptProblem::WritableByOthers => "other users could change it".to_owned(),
        ScriptProblem::NotYours => "it belongs to another user".to_owned(),
        ScriptProblem::Unreadable(why) => why.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{symlink, PermissionsExt};

    use super::*;
    use crate::tools::testing::{scratch_dir, script, scripts, wait_for_lines};

    pub(super) const CALLS: ProcessCalls =
        ProcessCalls { own_uid: caute_ffi::own_uid, kill_group: caute_ffi::kill_group, wait_exited: caute_ffi::wait_exited };

    fn set_mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A folder whose rights do not depend on the umask of the test run.
    pub(super) fn folder(test: &str) -> PathBuf {
        let dir = scratch_dir(test).join("scripts");
        std::fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o700);
        dir
    }

    fn listed(dir: &Path) -> Vec<(String, Option<ScriptProblem>)> {
        let FolderState::Files(files) = ScriptDir::new(dir.to_owned(), CALLS).list().state else { panic!("no files") };
        let mut files: Vec<_> = files.into_iter().map(|found| (found.file.into_string().unwrap(), found.problem)).collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }

    #[test]
    fn files_are_judged_by_kind_rights_and_owner() {
        let dir = folder("scripts-rights");
        for (name, mode) in [("good", 0o755), ("own", 0o700), ("plain.sh", 0o644), ("open-text", 0o666), ("group", 0o775), ("world", 0o757)] {
            std::fs::write(dir.join(name), "#!/bin/sh\n").unwrap();
            set_mode(&dir.join(name), mode);
        }
        std::fs::create_dir(dir.join("folder")).unwrap();
        symlink("/dev/null", dir.join("device")).unwrap();
        symlink(dir.join("gone"), dir.join("lost")).unwrap();
        let listed = listed(&dir);
        let problem = |name: &str| listed.iter().find(|(file, _)| file == name).map(|(_, problem)| problem.clone());
        assert_eq!(problem("good"), Some(None));
        assert_eq!(problem("own"), Some(None));
        assert_eq!(problem("plain.sh"), Some(Some(ScriptProblem::NotExecutable)));
        assert_eq!(problem("open-text"), Some(Some(ScriptProblem::NotExecutable)));
        assert_eq!(problem("group"), Some(Some(ScriptProblem::WritableByOthers)));
        assert_eq!(problem("world"), Some(Some(ScriptProblem::WritableByOthers)));
        assert_eq!(problem("folder"), None);
        assert_eq!(problem("device"), None);
        assert!(matches!(problem("lost"), Some(Some(ScriptProblem::Unreadable(_)))));
    }

    #[test]
    fn a_link_is_judged_by_its_target_and_the_targets_folder() {
        let dir = folder("scripts-links");
        let other = dir.parent().unwrap().join("elsewhere");
        std::fs::create_dir(&other).unwrap();
        set_mode(&other, 0o755);
        std::fs::write(other.join("tool"), "#!/bin/sh\n").unwrap();
        set_mode(&other.join("tool"), 0o755);
        symlink(other.join("tool"), dir.join("tool")).unwrap();
        // The system's own programs belong to root.
        symlink("/bin/cat", dir.join("cat")).unwrap();
        assert_eq!(listed(&dir), [("cat".to_owned(), None), ("tool".to_owned(), None)]);
        set_mode(&other, 0o777);
        assert_eq!(listed(&dir)[1].1, Some(ScriptProblem::WritableByOthers));
        set_mode(&other, 0o1777);
        assert_eq!(listed(&dir)[1].1, None, "sticky: others cannot replace it");
        set_mode(&other, 0o755);
        set_mode(&other.join("tool"), 0o777);
        assert_eq!(listed(&dir)[1].1, Some(ScriptProblem::WritableByOthers));
    }

    #[test]
    fn a_file_of_another_user_is_refused() {
        let dir = folder("scripts-owner");
        std::fs::write(dir.join("mine"), "#!/bin/sh\n").unwrap();
        set_mode(&dir.join("mine"), 0o755);
        // Seen by somebody else (not root), what is mine is another user's.
        let stranger = ProcessCalls { own_uid: || caute_ffi::own_uid() + 1, ..CALLS };
        let listing = ScriptDir::new(dir.clone(), stranger).list();
        assert_eq!(listing.state, FolderState::Refused(ScriptProblem::NotYours));
        assert_eq!(check_file(&dir, OsStr::new("mine"), caute_ffi::own_uid() + 1), Checked::Refused(ScriptProblem::NotYours));
    }

    #[test]
    fn the_folder_must_be_there_be_a_folder_and_be_closed_to_others() {
        let dir = folder("scripts-folder");
        let state = |path: &Path| ScriptDir::new(path.to_owned(), CALLS).list().state;
        assert_eq!(state(&dir), FolderState::Files(Vec::new()));
        assert_eq!(state(&dir.join("absent")), FolderState::Missing);
        std::fs::write(dir.join("file"), "").unwrap();
        assert!(matches!(state(&dir.join("file")), FolderState::Refused(ScriptProblem::Unreadable(_))));
        symlink(dir.join("nowhere"), dir.join("lost")).unwrap();
        assert!(matches!(state(&dir.join("lost")), FolderState::Refused(ScriptProblem::Unreadable(_))));
        set_mode(&dir, 0o770);
        assert_eq!(state(&dir), FolderState::Refused(ScriptProblem::WritableByOthers));
    }

    #[test]
    fn only_a_plain_name_is_a_file_of_the_folder() {
        let dir = folder("scripts-names");
        std::fs::write(dir.parent().unwrap().join("outside"), "#!/bin/sh\n").unwrap();
        set_mode(&dir.parent().unwrap().join("outside"), 0o755);
        for name in ["../outside", "/bin/cat", ".", "..", "", "./x"] {
            assert_eq!(check_file(&dir, OsStr::new(name), caute_ffi::own_uid()), Checked::NoFile, "{name:?}");
        }
    }

    #[test]
    fn showing_the_folder_makes_it_for_the_user_only() {
        let _scripts = scripts();
        let base = scratch_dir("scripts-show");
        let call = base.join("call");
        let tool = script(&base, "xdg-open", &format!("printf '%s\\n' \"$1\" > '{}'", call.display()));
        let wanted = base.join("config/caute/scripts");
        let dir = ScriptDir::new(wanted.clone(), CALLS).with_opener(SystemOpener::with_tool(Some(tool)));
        assert_eq!(dir.list().state, FolderState::Missing);
        assert!(!wanted.exists(), "looking makes nothing");
        dir.show().unwrap();
        assert_eq!(wanted.metadata().unwrap().mode() & 0o777, 0o700);
        assert_eq!(wait_for_lines(&call, 1), format!("{}\n", wanted.display()));
        assert_eq!(dir.list().state, FolderState::Files(Vec::new()));
        // A folder that is there keeps its files and its rights.
        set_mode(&wanted, 0o755);
        dir.show().unwrap();
        assert_eq!(wanted.metadata().unwrap().mode() & 0o777, 0o755);
    }
}
