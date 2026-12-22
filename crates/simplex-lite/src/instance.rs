//! One window per data folder: a second start of the program on the same
//! data asks the running one to show its window (it may be hidden in the
//! tray) and ends, instead of starting and then being refused the data.
//!
//! The running program listens on a unix socket whose name is derived from
//! the data folder; a second one connects and writes `show`. This is in
//! front of the data lock, not instead of it: the lock still decides who
//! may open the database.
//!
//! The socket must be reachable by this user only, so it lives in a folder
//! private to the user: `$XDG_RUNTIME_DIR`, else `<state>/simplex-lite/run`
//! created with mode 0700. A folder that is not ours or is open to others
//! disables the feature rather than using it. On top of that, a connection
//! from another user is not answered (`SO_PEERCRED`), and only the word
//! `show` is accepted, read with a size limit and a timeout.
//!
//! Two programs starting at once take turns through a lock on a sibling
//! file, so neither can remove the other's fresh socket; a socket left by a
//! crash is replaced only after connecting to it failed.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The one request there is.
const SHOW: &[u8] = b"show\n";
/// A request is read for at most this long.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a start waits for another start to finish claiming.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Who is who on this system, given by `main.rs` (the only place that may
/// name the infrastructure crates that ask the kernel).
#[derive(Clone, Copy)]
pub struct Users {
    /// The user this program runs as.
    pub own_uid: u32,
    /// The user at the other end of a local socket.
    pub peer_uid: fn(&UnixStream) -> io::Result<u32>,
}

impl std::fmt::Debug for Users {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Users").field("own_uid", &self.own_uid).finish_non_exhaustive()
    }
}

/// What a start found.
#[derive(Debug)]
pub enum Claim {
    /// No other copy runs on this data: this one listens.
    First(Listener),
    /// Another copy runs and was asked to show its window.
    Shown,
}

/// The socket of the running copy; removed when dropped.
#[derive(Debug)]
pub struct Listener {
    socket: UnixListener,
    path: PathBuf,
    users: Users,
    /// The socket file this listener made, so dropping it never removes
    /// another copy's socket that replaced it.
    made: (u64, u64),
}

/// Where the socket for the data folder `key` is: a short hash keeps the
/// name inside the 108 bytes a socket path may have.
pub fn socket_path(runtime_dir: &Path, key: &str) -> PathBuf {
    // FNV-1a: stable across builds, unlike the standard hasher.
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    runtime_dir.join(format!("simplex-lite-{hash:016x}.sock"))
}

/// The lock that makes claims take turns; it is never removed (removing a
/// lock file someone waits on would let a third start in).
fn lock_path(socket: &Path) -> PathBuf {
    socket.with_extension("lock")
}

/// Holds the claim lock until dropped.
struct Turn(File);

impl Turn {
    fn take(socket: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(lock_path(socket))?;
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self(file)),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                Err(std::fs::TryLockError::WouldBlock) => return Err(io::ErrorKind::TimedOut.into()),
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Asks a running copy to show itself, or starts listening.
pub fn claim(path: &Path, users: Users) -> io::Result<Claim> {
    let _turn = Turn::take(path)?;
    match UnixStream::connect(path) {
        Ok(mut stream) => {
            // A socket in a private folder is ours; checked anyway, so a
            // foreign program is never told anything.
            if (users.peer_uid)(&stream)? != users.own_uid {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the instance socket belongs to another user"));
            }
            stream.set_write_timeout(Some(READ_TIMEOUT))?;
            stream.write_all(SHOW)?;
            return Ok(Claim::Shown);
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        // Nobody accepts on it: left behind by a copy that ended badly.
        // Linux says "refused" for a file that is no socket at all too: only
        // a socket of this user is replaced.
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            let meta = std::fs::symlink_metadata(path)?;
            if !meta.file_type().is_socket() || meta.uid() != users.own_uid {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "something that is not our socket is in its place"));
            }
            std::fs::remove_file(path)?;
        }
        // Anything else (no permission, say) is not ours to replace.
        Err(e) => return Err(e),
    }
    let socket = UnixListener::bind(path)?;
    let meta = std::fs::symlink_metadata(path)?;
    Ok(Claim::First(Listener { socket, path: path.to_owned(), users, made: (meta.dev(), meta.ino()) }))
}

/// Whether `stream` carries a `show` from this user.
fn is_show_request(stream: &mut UnixStream, users: Users) -> bool {
    if !(users.peer_uid)(stream).is_ok_and(|uid| uid == users.own_uid) {
        return false;
    }
    if stream.set_read_timeout(Some(READ_TIMEOUT)).is_err() {
        return false;
    }
    // One byte more than the request, so a longer message is refused.
    let mut word = Vec::with_capacity(SHOW.len() + 1);
    let deadline = Instant::now() + READ_TIMEOUT;
    let mut limited = stream.take(SHOW.len() as u64 + 1);
    let mut buf = [0u8; 8];
    while Instant::now() < deadline {
        match limited.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                word.extend_from_slice(&buf[..n]);
                if word.as_slice() == SHOW {
                    return true;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    false
}

impl Listener {
    /// Calls `show` on a thread of its own for each request, for as long as
    /// `show` returns true. The thread sleeps in `accept` between requests.
    /// Requests are taken one at a time; a slow sender is cut off after
    /// the read timeout.
    pub fn serve(self, show: impl Fn() -> bool + Send + 'static) -> io::Result<()> {
        std::thread::Builder::new().name("instance".to_owned()).spawn(move || {
            for stream in self.socket.incoming() {
                let Ok(mut stream) = stream else { continue };
                if is_show_request(&mut stream, self.users) && !show() {
                    break;
                }
            }
            drop(self);
        })?;
        Ok(())
    }
}

impl Listener {
    /// A handle that removes the socket when dropped, for the code that
    /// ends the program while the listening thread still sleeps in `accept`.
    pub fn socket_file(&self) -> SocketFile {
        SocketFile { path: self.path.clone(), made: self.made }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        drop(self.socket_file());
    }
}

/// The socket file a listener made; removed when dropped, but only while it
/// is still that file (a later copy may have replaced it).
#[derive(Debug)]
pub struct SocketFile {
    path: PathBuf,
    made: (u64, u64),
}

impl Drop for SocketFile {
    fn drop(&mut self) {
        // Under the claim lock, so a start in progress is not cut short.
        let Ok(_turn) = Turn::take(&self.path) else { return };
        if std::fs::symlink_metadata(&self.path).is_ok_and(|meta| (meta.dev(), meta.ino()) == self.made) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The folder for the socket: `$XDG_RUNTIME_DIR`, else a private folder in
/// this program's state folder; `None` when neither is safe to use (the
/// feature is then off: every start is a first start).
pub fn runtime_dir(env: impl Fn(&str) -> Option<String>, own_uid: u32) -> Option<PathBuf> {
    let set = |name: &str| env(name).filter(|dir| dir.starts_with('/'));
    if let Some(dir) = set("XDG_RUNTIME_DIR") {
        let dir = PathBuf::from(dir);
        return is_private(&dir, own_uid).then_some(dir);
    }
    let state = match set("XDG_STATE_HOME") {
        Some(state) => PathBuf::from(state),
        None => PathBuf::from(set("HOME")?).join(".local/state"),
    };
    private_dir(&state.join("simplex-lite").join("run"), own_uid)
}

/// Makes `dir` (mode 0700; parents with the usual mode) and checks it.
fn private_dir(dir: &Path, own_uid: u32) -> Option<PathBuf> {
    if let Some(parent) = dir.parent() {
        DirBuilder::new().recursive(true).create(parent).ok()?;
    }
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return None,
    }
    is_private(dir, own_uid).then(|| dir.to_owned())
}

/// A real folder (not a link), owned by this user, closed to everyone else.
fn is_private(dir: &Path, own_uid: u32) -> bool {
    std::fs::symlink_metadata(dir)
        .is_ok_and(|meta| meta.is_dir() && meta.uid() == own_uid && meta.mode() & 0o077 == 0)
}

/// The data folder as the core will use it, as the key of the socket.
pub fn data_key(data_dir: Option<&Path>, env: impl Fn(&str) -> Option<String>) -> String {
    let dir = match data_dir {
        Some(dir) => dir.to_owned(),
        None => match env("XDG_DATA_HOME").filter(|dir| !dir.is_empty()) {
            Some(data) => PathBuf::from(data).join("simplex"),
            None => PathBuf::from(env("HOME").unwrap_or_default()).join(".local/share/simplex"),
        },
    };
    std::path::absolute(&dir).unwrap_or(dir).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;

    /// This process's user, read from `/proc` so the tests need no kernel
    /// calls of their own.
    fn self_uid() -> u32 {
        std::fs::metadata("/proc/self").unwrap().uid()
    }

    /// Every peer of these tests is this process.
    fn users() -> Users {
        Users { own_uid: self_uid(), peer_uid: |_| Ok(self_uid()) }
    }

    fn runtime_dir_for(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        runtime_dir(env, self_uid())
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("simplex-lite-instance-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        DirBuilder::new().mode(0o700).recursive(true).create(&dir).unwrap();
        dir
    }

    #[test]
    fn a_second_start_asks_the_first_to_show_itself() {
        let path = socket_path(&scratch("show"), "/data/a");
        let Claim::First(listener) = claim(&path, users()).unwrap() else { panic!("nobody listens yet") };
        let (tx, rx) = mpsc::channel();
        listener.serve(move || tx.send(()).is_ok()).unwrap();
        assert!(matches!(claim(&path, users()).unwrap(), Claim::Shown));
        rx.recv_timeout(Duration::from_secs(5)).expect("the first copy heard it");
        assert!(matches!(claim(&path, users()).unwrap(), Claim::Shown));
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn only_the_exact_word_is_heard() {
        let path = socket_path(&scratch("words"), "/data/w");
        let Claim::First(listener) = claim(&path, users()).unwrap() else { panic!() };
        let (tx, rx) = mpsc::channel();
        listener.serve(move || tx.send(()).is_ok()).unwrap();
        for wrong in [&b"show\nshow\n"[..], b"shoW\n", b"sh", b"", &[b'x'; 4096]] {
            let mut stream = UnixStream::connect(&path).unwrap();
            let _ = stream.write_all(wrong);
            drop(stream);
        }
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        // Sent in pieces, the word still counts.
        let mut stream = UnixStream::connect(&path).unwrap();
        stream.write_all(b"sh").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        stream.write_all(b"ow\n").unwrap();
        drop(stream);
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn a_socket_left_behind_is_taken_over() {
        let path = socket_path(&scratch("stale"), "/data/b");
        // Bound and closed without removing the file: nobody accepts on it.
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let Claim::First(listener) = claim(&path, users()).unwrap() else { panic!("a dead socket is not a copy") };
        drop(listener);
        assert!(!path.exists(), "the socket goes with the listener");
    }

    #[test]
    fn a_file_that_is_not_a_socket_is_left_alone() {
        let path = socket_path(&scratch("file"), "/data/c");
        std::fs::write(&path, "mine").unwrap();
        assert!(claim(&path, users()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn a_listener_does_not_remove_a_socket_that_replaced_it() {
        let path = socket_path(&scratch("replaced"), "/data/d");
        let Claim::First(old) = claim(&path, users()).unwrap() else { panic!() };
        std::fs::remove_file(&path).unwrap();
        let Claim::First(new) = claim(&path, users()).unwrap() else { panic!() };
        drop(old);
        assert!(path.exists(), "the newer socket stays");
        drop(new);
        assert!(!path.exists());
    }

    #[test]
    fn simultaneous_starts_make_one_first() {
        let path = socket_path(&scratch("race"), "/data/e");
        let (tx, rx) = mpsc::channel();
        let starts: Vec<_> = (0..8)
            .map(|_| {
                let (path, tx) = (path.clone(), tx.clone());
                std::thread::spawn(move || match claim(&path, users()).unwrap() {
                    Claim::First(listener) => {
                        let tx = tx.clone();
                        listener.serve(move || tx.send(()).is_ok()).unwrap();
                        true
                    }
                    Claim::Shown => false,
                })
            })
            .collect();
        let firsts = starts.into_iter().map(|start| start.join().unwrap()).filter(|first| *first).count();
        assert_eq!(firsts, 1);
        for _ in 0..7 {
            rx.recv_timeout(Duration::from_secs(5)).expect("every other start was heard");
        }
    }

    #[test]
    fn the_folder_must_be_private() {
        let base = scratch("private");
        let env_with = |runtime: Option<PathBuf>, home: PathBuf| {
            move |name: &str| match name {
                "XDG_RUNTIME_DIR" => runtime.as_ref().map(|dir| dir.display().to_string()),
                "HOME" => Some(home.display().to_string()),
                _ => None,
            }
        };
        // No runtime folder: one is made in the state folder, mode 0700.
        let made = runtime_dir_for(env_with(None, base.join("home"))).unwrap();
        assert_eq!(made, base.join("home/.local/state/simplex-lite/run"));
        assert_eq!(std::fs::metadata(&made).unwrap().mode() & 0o777, 0o700);
        // Opened to others since: refused, not repaired.
        std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(runtime_dir_for(env_with(None, base.join("home"))), None);
        // A runtime folder open to others, or a relative one, is not used either.
        let open = base.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(runtime_dir_for(env_with(Some(open), base.join("home"))), None);
        assert_eq!(runtime_dir_for(env_with(Some(base.clone()), base.join("home"))), Some(base.clone()));
        let relative = |name: &str| (name == "XDG_RUNTIME_DIR" || name == "HOME").then(|| "rel".to_owned());
        assert_eq!(runtime_dir_for(relative), None);
        // A link to a private folder is not a private folder.
        let link = base.join("link");
        std::os::unix::fs::symlink(&base, &link).unwrap();
        assert_eq!(runtime_dir_for(env_with(Some(link), base.join("home"))), None);
    }

    #[test]
    fn paths_follow_the_data_folder() {
        let env = |name: &str| match name {
            "HOME" => Some("/home/u".to_owned()),
            _ => None,
        };
        assert_eq!(data_key(None, env), "/home/u/.local/share/simplex");
        assert_eq!(data_key(Some(Path::new("/d")), env), "/d");
        let a = socket_path(Path::new("/run"), "/a");
        assert_ne!(a, socket_path(Path::new("/run"), "/b"));
        assert_eq!(a, socket_path(Path::new("/run"), "/a"));
    }
}
