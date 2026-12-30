//! Waiting for files to appear in a folder (Linux `inotify`), without polling.
//!
//! The guard of the classic app's data waits for `simplex.show` to appear;
//! looking for it several times a second would wake an idle program for
//! nothing. It lives in this crate because it needs system calls, and this is
//! the only crate where `unsafe` is allowed. It has nothing to do with the
//! chat core.

use std::ffi::{CString, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Watches one folder for files that are created in it or moved into it.
#[derive(Debug)]
pub struct FolderWatch {
    inotify: OwnedFd,
    /// Read end of a pipe whose write end the [`WatchWaker`]s hold.
    wake_read: OwnedFd,
    wake_write: Arc<OwnedFd>,
}

/// Ends a [`FolderWatch::wait`] in progress from another thread.
#[derive(Debug, Clone)]
pub struct WatchWaker {
    write: Arc<OwnedFd>,
}

/// What a wait ended with.
#[derive(Debug, PartialEq, Eq)]
pub enum WatchEvent {
    /// These names appeared in the folder.
    Created(Vec<OsString>),
    /// A [`WatchWaker`] was used.
    Woken,
    /// The time ran out.
    TimedOut,
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

impl FolderWatch {
    /// Starts watching `folder`, which must exist.
    pub fn new(folder: &Path) -> io::Result<Self> {
        let path = CString::new(folder.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: plain system call with flags; the returned descriptor is checked and owned below.
        let fd = check(unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) })?;
        // SAFETY: `fd` is a fresh descriptor that nothing else owns.
        let inotify = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: a valid inotify descriptor and a NUL-terminated path that outlives the call.
        check(unsafe { libc::inotify_add_watch(inotify.as_raw_fd(), path.as_ptr(), libc::IN_CREATE | libc::IN_MOVED_TO) })?;
        let mut ends = [0 as libc::c_int; 2];
        // SAFETY: `ends` has room for the two descriptors `pipe2` writes.
        check(unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) })?;
        // SAFETY: both descriptors were just created by `pipe2` and are owned only here.
        let (wake_read, wake_write) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
        Ok(Self { inotify, wake_read, wake_write: Arc::new(wake_write) })
    }

    pub fn waker(&self) -> WatchWaker {
        WatchWaker { write: Arc::clone(&self.wake_write) }
    }

    /// Sleeps until a file appears, a waker is used, or `timeout` (`None`:
    /// no limit) runs out.
    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<WatchEvent> {
        let mut fds = [
            libc::pollfd { fd: self.inotify.as_raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: self.wake_read.as_raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        let millis = timeout.map_or(-1, |time| libc::c_int::try_from(time.as_millis()).unwrap_or(libc::c_int::MAX));
        // SAFETY: `fds` is an array of two initialised `pollfd`s, and its length is passed.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, millis) };
        match check(ready) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(WatchEvent::TimedOut),
            Err(error) => return Err(error),
            Ok(0) => return Ok(WatchEvent::TimedOut),
            Ok(_) => {}
        }
        if fds[1].revents != 0 {
            let mut byte = [0u8; 64];
            // SAFETY: reads at most `byte.len()` bytes into the buffer from an owned descriptor.
            let _ = unsafe { libc::read(self.wake_read.as_raw_fd(), byte.as_mut_ptr().cast(), byte.len()) };
            return Ok(WatchEvent::Woken);
        }
        Ok(WatchEvent::Created(self.read_names()?))
    }

    fn read_names(&self) -> io::Result<Vec<OsString>> {
        let mut buffer = [0u8; 4096];
        // SAFETY: reads at most `buffer.len()` bytes into the buffer from an owned descriptor.
        let length = unsafe { libc::read(self.inotify.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
        if length < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::WouldBlock { Ok(Vec::new()) } else { Err(error) };
        }
        let length = length as usize;
        let header = std::mem::size_of::<libc::inotify_event>();
        let mut names = Vec::new();
        let mut at = 0;
        while at + header <= length {
            // SAFETY: `at + header <= length` bytes are initialised; the read is unaligned-safe.
            let event: libc::inotify_event = unsafe { std::ptr::read_unaligned(buffer.as_ptr().add(at).cast()) };
            let name_start = at + header;
            let name_end = (name_start + event.len as usize).min(length);
            let raw = &buffer[name_start..name_end];
            let name = raw.split(|byte| *byte == 0).next().unwrap_or_default();
            if !name.is_empty() {
                names.push(OsString::from_vec(name.to_vec()));
            }
            at = name_end;
        }
        Ok(names)
    }
}

impl WatchWaker {
    pub fn wake(&self) {
        // SAFETY: writes one byte from a valid buffer to an owned descriptor; a full pipe is fine (already woken).
        let _ = unsafe { libc::write(self.write.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("caute-ffi-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_new_file_ends_the_wait() {
        let dir = folder("create");
        let watch = FolderWatch::new(&dir).unwrap();
        assert_eq!(watch.wait(Some(Duration::from_millis(10))).unwrap(), WatchEvent::TimedOut);
        std::fs::write(dir.join("simplex.show"), "").unwrap();
        assert_eq!(watch.wait(Some(Duration::from_secs(5))).unwrap(), WatchEvent::Created(vec!["simplex.show".into()]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_waker_ends_the_wait_from_another_thread() {
        let dir = folder("wake");
        let watch = FolderWatch::new(&dir).unwrap();
        let waker = watch.waker();
        let started = Instant::now();
        let thread = std::thread::spawn(move || waker.wake());
        assert_eq!(watch.wait(None).unwrap(), WatchEvent::Woken);
        thread.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(30));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
