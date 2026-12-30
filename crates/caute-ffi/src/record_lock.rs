//! A POSIX record lock on the first byte of a file, held for as long as the
//! value lives.
//!
//! This is the lock the classic SimpleX desktop app (a Java program) takes
//! on `simplex.started` to mark a running instance: `FileChannel.tryLock(0,
//! 1, false)` is an `fcntl(F_SETLK)` write lock on byte 0. Taking the same
//! lock here makes a classic app that is started later see "already running".
//! `std::fs::File::lock` cannot do it: that is `flock`, a different kind of
//! lock which `fcntl` locks do not see.
//!
//! It lives in this crate because it needs `fcntl`, and this is the only
//! crate where `unsafe` is allowed. It has nothing to do with the chat core.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Why the lock was not taken.
#[derive(Debug)]
pub enum RecordLockError {
    /// Another process holds it; its id when the system tells.
    Held { pid: Option<i32> },
    /// The file could not be opened or locked.
    Io(io::Error),
}

impl std::fmt::Display for RecordLockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Held { pid: Some(pid) } => write!(f, "held by process {pid}"),
            Self::Held { pid: None } => f.write_str("held by another process"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RecordLockError {}

/// A write lock on byte 0 of a file. Dropping it gives the lock back.
///
/// POSIX record locks belong to the process, not to the open file: closing
/// *any* descriptor of the same file in this process releases them. So while
/// this value lives, nothing else in the process may open and close the file.
#[derive(Debug)]
pub struct RecordLock {
    file: File,
}

/// The description of "a write lock on byte 0", or of its release.
fn first_byte(kind: libc::c_short) -> libc::flock {
    // SAFETY: `flock` is a plain C struct of integers; all-zero is a valid value of it.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = kind;
    lock.l_whence = libc::SEEK_SET as libc::c_short;
    lock.l_start = 0;
    lock.l_len = 1;
    lock
}

impl RecordLock {
    /// Takes the lock without waiting. The file is created when missing (as
    /// the classic app creates it) and never written to.
    pub fn acquire(path: &Path) -> Result<Self, RecordLockError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o644)
            .open(path)
            .map_err(RecordLockError::Io)?;
        let wanted = first_byte(libc::F_WRLCK as libc::c_short);
        // SAFETY: the descriptor is open for as long as `file` lives, and
        // `wanted` is a valid `flock` that outlives the call; F_SETLK only reads it.
        let taken = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &wanted) };
        if taken == 0 {
            return Ok(Self { file });
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            // Both mean "someone else has it" (POSIX allows either).
            Some(libc::EACCES | libc::EAGAIN) => Err(RecordLockError::Held { pid: holder(&file) }),
            _ => Err(RecordLockError::Io(error)),
        }
    }
}

/// Who holds a lock in the way of ours, when the system can tell.
fn holder(file: &File) -> Option<i32> {
    let mut probe = first_byte(libc::F_WRLCK as libc::c_short);
    // SAFETY: the descriptor is open, and `probe` is a valid `flock` the
    // call may write the conflicting lock into; it lives until the call returns.
    let asked = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut probe) };
    (asked == 0 && probe.l_type != libc::F_UNLCK as libc::c_short && probe.l_pid > 0).then_some(probe.l_pid)
}

impl Drop for RecordLock {
    fn drop(&mut self) {
        // Closing the file would release the lock too; unlocking first does
        // not depend on that and leaves no moment in which a child process
        // being started still shares the descriptor.
        let release = first_byte(libc::F_UNLCK as libc::c_short);
        // SAFETY: the descriptor is still open (the file is dropped after
        // this), and `release` is a valid `flock` that outlives the call.
        unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_SETLK, &release) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn scratch(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().join(format!("caute-ffi-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Record locks do not conflict inside one process, so the other side of
    /// each test is a real second process: this test binary started again,
    /// running only [`helper_holds_the_lock_until_told`].
    fn second_process(lock_file: &Path) -> std::process::Child {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "record_lock::tests::helper_holds_the_lock_until_told", "--nocapture", "--ignored"])
            .env("CAUTE_RECORD_LOCK_HELPER", lock_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn wait_for_line(child: &mut std::process::Child, wanted: &str) {
        use std::io::BufRead;
        let stdout = child.stdout.as_mut().unwrap();
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0, "the helper ended without saying `{wanted}`");
            if line.contains(wanted) {
                return;
            }
        }
    }

    #[test]
    #[ignore = "run by the other tests as a second process"]
    fn helper_holds_the_lock_until_told() {
        let Some(path) = std::env::var_os("CAUTE_RECORD_LOCK_HELPER") else { return };
        match RecordLock::acquire(Path::new(&path)) {
            Ok(_lock) => {
                println!("helper: locked");
                // Holds the lock until the parent closes our input.
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
            }
            Err(RecordLockError::Held { pid }) => println!("helper: held by {pid:?}"),
            Err(RecordLockError::Io(error)) => println!("helper: error {error}"),
        }
    }

    #[test]
    fn a_second_process_is_refused_and_told_who_holds_the_lock() {
        let folder = scratch("lock-held");
        let path = folder.join("simplex.started");
        let lock = RecordLock::acquire(&path).unwrap();
        assert!(path.exists());
        let mut other = second_process(&path);
        wait_for_line(&mut other, &format!("held by Some({})", std::process::id()));
        other.wait().unwrap();

        // Once given back, the other process gets it, and this one is refused.
        drop(lock);
        let mut other = second_process(&path);
        wait_for_line(&mut other, "locked");
        match RecordLock::acquire(&path) {
            Err(RecordLockError::Held { pid }) => assert_eq!(pid, Some(other.id() as i32)),
            other => panic!("expected the lock to be held: {other:?}"),
        }
        drop(other.stdin.take());
        other.wait().unwrap();
        // The lock went with its process.
        RecordLock::acquire(&path).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_lock_shows_in_the_kernels_table_as_the_classic_apps_does() {
        let folder = scratch("lock-table");
        let path = folder.join("simplex.started");
        let _lock = RecordLock::acquire(&path).unwrap();
        use std::os::unix::fs::MetadataExt;
        let inode = std::fs::metadata(&path).unwrap().ino();
        let table = std::fs::read_to_string("/proc/locks").unwrap();
        // `N: POSIX  ADVISORY  WRITE <pid> <dev>:<inode> 0 0`
        let ours = table.lines().find(|line| line.contains(&format!(":{inode} ")) && line.contains("POSIX"));
        let line = ours.unwrap_or_else(|| panic!("no POSIX lock on inode {inode} in:\n{table}"));
        assert!(line.contains("WRITE") && line.contains(&format!(" {} ", std::process::id())) && line.trim_end().ends_with("0 0"), "{line}");
    }

    #[test]
    fn an_unusable_path_is_an_io_error() {
        let folder = scratch("lock-io");
        assert!(matches!(RecordLock::acquire(&folder), Err(RecordLockError::Io(_))));
        assert!(matches!(RecordLock::acquire(&folder.join("missing/simplex.started")), Err(RecordLockError::Io(_))));
        assert!(RecordLockError::Held { pid: Some(7) }.to_string().contains('7'));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
