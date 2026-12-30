//! The instance guard for data that the classic SimpleX desktop app may
//! open too.
//!
//! [`caute_platform::DataLock`] keeps a second copy of this program out and
//! refuses to start while the classic app runs. It cannot stop the classic
//! app from being started *later*: that app knows nothing of this program's
//! lock. So this guard also takes the classic app's own lock, the `fcntl`
//! lock on `<data>/simplex.started` (`SingleInstance.kt`), and holds it for
//! as long as the data is in use.
//!
//! A classic app that then starts finds the lock taken, takes this program
//! for a running copy of itself, and asks that copy to show its window by
//! creating `<data>/simplex.show`. It waits a second for the file to be
//! removed; if it is not, it offers the user to "start anyway", which would
//! put two programs on one database. This guard therefore plays the part of
//! the running copy: a small thread removes the file as soon as it appears,
//! the classic app exits quietly, and the user is told why through the
//! notifier.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use caute_application::ports::{InstanceGuard, Notifier};
use caute_application::{AppError, Result};
use caute_ffi::{FolderWatch, RecordLock, RecordLockError, WatchEvent, WatchWaker};

/// How often the request file is looked for when the folder cannot be
/// watched (no inotify). The classic app waits one second for an answer, so
/// this must stay well below that. Normally the file is noticed through
/// inotify the moment it appears, and nothing is looked at in between.
const WATCH_EVERY: Duration = Duration::from_millis(200);

struct Held {
    _classic: Option<RecordLock>,
    stop: Arc<AtomicBool>,
    watcher: Option<JoinHandle<()>>,
    waker: Option<WatchWaker>,
}

/// An instance guard that also holds the classic app's lock.
pub struct SharedDataGuard {
    own: Arc<dyn InstanceGuard>,
    classic_lock_file: PathBuf,
    show_file: PathBuf,
    notifier: Arc<dyn Notifier>,
    /// Called as well when the classic app asks to show the running copy.
    show: Option<crate::Hook>,
    held: Mutex<Option<Held>>,
}

impl std::fmt::Debug for SharedDataGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedDataGuard").field("classic_lock_file", &self.classic_lock_file).finish_non_exhaustive()
    }
}

impl SharedDataGuard {
    /// `own` is this program's guard, taken first. `data_dir` is the folder
    /// the classic app would use: its `simplex.started` is locked.
    pub fn new(own: Arc<dyn InstanceGuard>, data_dir: impl Into<PathBuf>, notifier: Arc<dyn Notifier>) -> Self {
        let data_dir = data_dir.into();
        Self {
            own,
            classic_lock_file: data_dir.join("simplex.started"),
            show_file: data_dir.join(SHOW_FILE),
            notifier,
            show: None,
            held: Mutex::new(None),
        }
    }

    /// A window front end shows its window when the classic app asks for
    /// the running copy (the user tried to open SimpleX: this is it).
    pub fn with_show_hook(mut self, show: crate::Hook) -> Self {
        self.show = Some(show);
        self
    }

    fn watch(&self, stop: Arc<AtomicBool>) -> (Option<JoinHandle<()>>, Option<WatchWaker>) {
        let (show_file, notifier, show) = (self.show_file.clone(), Arc::clone(&self.notifier), self.show.clone());
        let folder = show_file.parent().map(PathBuf::from).unwrap_or_default();
        let watch = FolderWatch::new(&folder).ok();
        let waker = watch.as_ref().map(FolderWatch::waker);
        let answer = move || {
            if show_file.exists() && std::fs::remove_file(&show_file).is_ok() {
                if let Some(show) = &show {
                    show();
                }
                notifier.notify(
                    "SimpleX desktop did not start",
                    "Caute is using the chat data. Close Caute first, then start SimpleX desktop.",
                );
            }
        };
        let thread = std::thread::Builder::new()
            .name("caute-classic-watch".to_owned())
            .spawn(move || match watch {
                Some(watch) => {
                    // A file made before the watch began is answered too.
                    answer();
                    while !stop.load(Ordering::Relaxed) {
                        match watch.wait(None) {
                            Ok(WatchEvent::Created(names)) if names.iter().any(|name| name == SHOW_FILE) => answer(),
                            Ok(_) => {}
                            // The watch broke: look now and then instead.
                            Err(_) => std::thread::sleep(WATCH_EVERY),
                        }
                    }
                }
                None => {
                    while !stop.load(Ordering::Relaxed) {
                        answer();
                        std::thread::sleep(WATCH_EVERY);
                    }
                }
            })
            .ok();
        (thread, waker)
    }
}

/// The classic app's request to show the running copy.
const SHOW_FILE: &str = "simplex.show";

impl InstanceGuard for SharedDataGuard {
    fn acquire(&self) -> Result<()> {
        let mut held = self.held.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if held.is_some() {
            return Ok(());
        }
        self.own.acquire()?;
        let classic = match RecordLock::acquire(&self.classic_lock_file) {
            Ok(lock) => Some(lock),
            Err(RecordLockError::Held { pid }) => {
                // It started between this program's checks and now.
                self.own.release();
                let who = pid.map_or_else(|| "another process".to_owned(), |pid| format!("process {pid}"));
                return Err(AppError::NotAllowed(format!(
                    "SimpleX desktop is running ({who}) and uses the same data; close it first"
                )));
            }
            // A folder that cannot hold the lock file (read-only, say) is no
            // reason not to run: the checks of the own guard still stand.
            Err(RecordLockError::Io(_)) => None,
        };
        // A request left over from an earlier run was not meant for this one.
        if classic.is_some() {
            let _ = std::fs::remove_file(&self.show_file);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (watcher, waker) = if classic.is_some() { self.watch(Arc::clone(&stop)) } else { (None, None) };
        *held = Some(Held { _classic: classic, stop, watcher, waker });
        Ok(())
    }

    fn release(&self) {
        let held = self.held.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        if let Some(mut held) = held {
            held.stop.store(true, Ordering::Relaxed);
            if let Some(waker) = &held.waker {
                waker.wake();
            }
            if let Some(watcher) = held.watcher.take() {
                let _ = watcher.join();
            }
            // The classic lock goes with `held`, then the own one.
            drop(held);
            self.own.release();
        }
    }
}

impl Drop for SharedDataGuard {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    use std::time::Instant;

    #[derive(Default)]
    struct Own {
        taken: AtomicU32,
        released: AtomicU32,
        refuse: bool,
    }

    impl InstanceGuard for Own {
        fn acquire(&self) -> Result<()> {
            if self.refuse {
                return Err(AppError::NotAllowed("taken".into()));
            }
            self.taken.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn release(&self) {
            self.released.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[derive(Default)]
    struct Told(Mutex<Vec<String>>);

    impl Notifier for Told {
        fn notify(&self, title: &str, _text: &str) {
            self.0.lock().unwrap().push(title.to_owned());
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("caute-wiring-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn classic_lock_lines(folder: &std::path::Path) -> usize {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(folder.join("simplex.started")) else { return 0 };
        let table = std::fs::read_to_string("/proc/locks").unwrap();
        table.lines().filter(|line| line.contains("POSIX") && line.contains(&format!(":{} ", meta.ino()))).count()
    }

    #[test]
    fn the_classic_lock_is_held_with_the_data_and_given_back_with_it() {
        let folder = scratch("guard-hold");
        let (own, told) = (Arc::new(Own::default()), Arc::new(Told::default()));
        // A request left by an earlier run.
        std::fs::write(folder.join("simplex.show"), b"").unwrap();
        let guard = SharedDataGuard::new(own.clone(), &folder, told.clone());
        guard.acquire().unwrap();
        guard.acquire().unwrap();
        assert_eq!(own.taken.load(Ordering::SeqCst), 1);
        assert_eq!(classic_lock_lines(&folder), 1);
        assert!(!folder.join("simplex.show").exists());
        assert!(told.0.lock().unwrap().is_empty(), "a stale request is removed without a word");

        guard.release();
        guard.release();
        assert_eq!(own.released.load(Ordering::SeqCst), 1);
        assert_eq!(classic_lock_lines(&folder), 0);
        // And it can be taken again.
        guard.acquire().unwrap();
        assert_eq!(classic_lock_lines(&folder), 1);
        drop(guard);
        assert_eq!(classic_lock_lines(&folder), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_classic_app_asking_for_the_window_is_answered_and_the_user_is_told() {
        let folder = scratch("guard-show");
        let (own, told) = (Arc::new(Own::default()), Arc::new(Told::default()));
        let shown = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&shown);
        let guard = SharedDataGuard::new(own, &folder, told.clone()).with_show_hook(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        guard.acquire().unwrap();
        // What the classic app does when it finds the lock taken.
        std::fs::write(folder.join("simplex.show"), b"").unwrap();
        let deadline = Instant::now() + Duration::from_millis(900);
        while folder.join("simplex.show").exists() {
            assert!(Instant::now() < deadline, "the request must be answered within the classic app's one second");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(told.0.lock().unwrap().as_slice(), ["SimpleX desktop did not start"]);
        assert_eq!(shown.load(Ordering::SeqCst), 1, "the window is shown too");
        guard.release();
        // Once the data is released nobody answers any more.
        std::fs::write(folder.join("simplex.show"), b"").unwrap();
        std::thread::sleep(WATCH_EVERY * 2);
        assert!(folder.join("simplex.show").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_refusal_of_the_own_guard_takes_nothing() {
        let folder = scratch("guard-refused");
        let own = Arc::new(Own { refuse: true, ..Own::default() });
        let guard = SharedDataGuard::new(own, &folder, Arc::new(Told::default()));
        assert!(matches!(guard.acquire(), Err(AppError::NotAllowed(_))));
        assert!(!folder.join("simplex.started").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_that_cannot_hold_the_lock_does_not_stop_the_program() {
        let own = Arc::new(Own::default());
        let guard = SharedDataGuard::new(own.clone(), "/nonexistent/caute-wiring/data", Arc::new(Told::default()));
        guard.acquire().unwrap();
        guard.release();
        assert_eq!((own.taken.load(Ordering::SeqCst), own.released.load(Ordering::SeqCst)), (1, 1));
    }
}
