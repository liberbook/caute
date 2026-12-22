//! One program per data folder.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Mutex;

use sx_application::ports::InstanceGuard;
use sx_application::{AppError, Result};

use crate::classic_probe::ClassicAppProbe;

/// Guards a data folder in two ways:
///
/// - against a second copy of this program: an own lock file, locked for as
///   long as this value holds it (the kernel drops the lock when the process
///   ends, however it ends);
/// - against the classic SimpleX desktop app, when a probe for it is given.
///   Two programs on one database would corrupt it.
#[derive(Debug)]
pub struct DataLock {
    lock_file: PathBuf,
    classic: Option<Box<dyn ClassicAppProbe>>,
    held: Mutex<Option<File>>,
}

impl DataLock {
    /// Guards only against a second copy of this program. `lock_file` is
    /// [`crate::DataPaths::lock_file`].
    pub fn new(lock_file: impl Into<PathBuf>) -> Self {
        Self {
            lock_file: lock_file.into(),
            classic: None,
            held: Mutex::new(None),
        }
    }

    /// Also refuses while the classic app runs. Leave it out for a data
    /// folder the classic app does not use.
    pub fn with_classic_check(mut self, probe: impl ClassicAppProbe + 'static) -> Self {
        self.classic = Some(Box::new(probe));
        self
    }

    fn refuse_if_classic_runs(&self) -> Result<()> {
        match self.classic.as_ref().and_then(|probe| probe.running()) {
            Some(found) => Err(AppError::NotAllowed(format!(
                "SimpleX desktop is running ({found}) and uses the same data; close it first"
            ))),
            None => Ok(()),
        }
    }

    fn io_error(&self, action: &str, error: &std::io::Error) -> AppError {
        AppError::Io(format!(
            "Cannot {action} the lock file {}: {error}",
            self.lock_file.display()
        ))
    }
}

impl InstanceGuard for DataLock {
    fn acquire(&self) -> Result<()> {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if held.is_some() {
            return Ok(());
        }
        // Asked first, so that nothing is created in the folder when the
        // classic app is there.
        self.refuse_if_classic_runs()?;

        if let Some(dir) = self.lock_file.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| self.io_error("create the folder of", &error))?;
        }
        // Not truncated: the file may belong to a running copy.
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&self.lock_file)
            .map_err(|error| self.io_error("open", &error))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let mut holder = String::new();
                let _ = file.read_to_string(&mut holder);
                let holder = holder.trim();
                let who = if holder.chars().all(|c| c.is_ascii_digit()) && !holder.is_empty() {
                    format!(" (process {holder})")
                } else {
                    String::new()
                };
                return Err(AppError::NotAllowed(format!(
                    "Another SimpleX Lite program{who} is already using this data; close it first"
                )));
            }
            Err(TryLockError::Error(error)) => return Err(self.io_error("lock", &error)),
        }
        // Asked again now that the lock is ours: the classic app may have
        // been starting during the first check.
        if let Err(refused) = self.refuse_if_classic_runs() {
            unlock(file);
            return Err(refused);
        }

        // For the message above only; the lock does not depend on it.
        let _ = file.set_len(0);
        let _ = file.seek(SeekFrom::Start(0));
        let _ = writeln!(file, "{}", std::process::id());
        *held = Some(file);
        Ok(())
    }

    /// The file stays: removing it could take it away from a copy that is
    /// just starting.
    fn release(&self) {
        let held = self
            .held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(file) = held {
            unlock(file);
        }
    }
}

impl Drop for DataLock {
    fn drop(&mut self) {
        self.release();
    }
}

/// Unlocks before closing. Closing alone is not enough at once: a child
/// process being started at this moment (a notification, say) shares the
/// open file until it has replaced itself with its program, and the lock
/// would live that long.
fn unlock(file: File) {
    let _ = file.unlock();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classic_probe::testing::FakeProbe;
    use crate::tools::testing::scratch_dir;
    use std::sync::atomic::Ordering;

    #[test]
    fn the_second_lock_on_the_same_data_fails_until_the_first_is_released() {
        let dir = scratch_dir("lock-twice");
        let first = DataLock::new(dir.join("simplex-lite.lock"));
        let second = DataLock::new(dir.join("simplex-lite.lock"));

        first.acquire().unwrap();
        let refused = second.acquire().unwrap_err();
        assert!(matches!(refused, AppError::NotAllowed(_)));
        let text = refused.to_string();
        assert!(text.contains("Another SimpleX Lite program"), "{text}");
        assert!(
            text.contains(&format!("process {}", std::process::id())),
            "{text}"
        );

        first.release();
        second.acquire().unwrap();
    }

    #[test]
    fn acquiring_twice_through_the_same_guard_is_fine() {
        let dir = scratch_dir("lock-again");
        let lock = DataLock::new(dir.join("simplex-lite.lock"));
        lock.acquire().unwrap();
        lock.acquire().unwrap();
        lock.release();
        lock.release();
        lock.acquire().unwrap();
    }

    #[test]
    fn dropping_the_guard_frees_the_data() {
        let dir = scratch_dir("lock-drop");
        let first = DataLock::new(dir.join("simplex-lite.lock"));
        first.acquire().unwrap();
        drop(first);
        DataLock::new(dir.join("simplex-lite.lock"))
            .acquire()
            .unwrap();
    }

    #[test]
    fn the_data_folder_is_created_when_missing() {
        let dir = scratch_dir("lock-new-dir");
        let lock = DataLock::new(dir.join("fresh/data/simplex-lite.lock"));
        lock.acquire().unwrap();
        let content = std::fs::read_to_string(dir.join("fresh/data/simplex-lite.lock")).unwrap();
        assert_eq!(content.trim(), std::process::id().to_string());
    }

    #[test]
    fn refuses_plainly_while_the_classic_app_runs_and_creates_nothing() {
        let dir = scratch_dir("lock-classic");
        let probe = FakeProbe::default();
        probe.running.store(true, Ordering::SeqCst);
        let lock =
            DataLock::new(dir.join("data/simplex-lite.lock")).with_classic_check(probe.clone());

        let refused = lock.acquire().unwrap_err();
        assert_eq!(
            refused,
            AppError::NotAllowed(
                "SimpleX desktop is running (process 4242) and uses the same data; close it first"
                    .to_owned()
            )
        );
        assert!(!dir.join("data").exists());

        // Once it is closed the data can be taken.
        probe.running.store(false, Ordering::SeqCst);
        lock.acquire().unwrap();
    }

    #[test]
    fn a_classic_app_that_starts_during_the_check_still_wins() {
        let dir = scratch_dir("lock-classic-race");
        // Quiet at the first question, running at the second.
        let probe = FakeProbe {
            running_from_call: 2,
            ..FakeProbe::default()
        };
        let path = dir.join("simplex-lite.lock");
        let lock = DataLock::new(&path).with_classic_check(probe.clone());

        assert!(matches!(lock.acquire(), Err(AppError::NotAllowed(_))));
        assert_eq!(probe.asked.load(Ordering::SeqCst), 2);
        // Our own lock was given back.
        DataLock::new(&path).acquire().unwrap();
    }

    #[test]
    fn without_a_probe_the_classic_app_is_not_looked_for() {
        let dir = scratch_dir("lock-no-probe");
        DataLock::new(dir.join("simplex-lite.lock"))
            .acquire()
            .unwrap();
    }

    #[test]
    fn an_unusable_lock_file_is_an_io_error() {
        let dir = scratch_dir("lock-io");
        // A folder where the file should be.
        std::fs::create_dir_all(dir.join("simplex-lite.lock")).unwrap();
        assert!(matches!(
            DataLock::new(dir.join("simplex-lite.lock")).acquire(),
            Err(AppError::Io(_))
        ));
    }
}
