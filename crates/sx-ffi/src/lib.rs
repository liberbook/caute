//! A safe handle on the SimpleX chat core, `libsimplex.so`.
//!
//! The core is a Haskell library with a small C interface: every function takes
//! and returns NUL-terminated UTF-8 strings (mostly JSON), and every returned
//! string is allocated with `malloc` and owned by the caller.
//!
//! This crate is a facade over that interface and the only place in the
//! workspace where `unsafe` is allowed. It knows nothing about the meaning of
//! the JSON it carries.
//!
//! Because of that rule it also holds the one other thing in the workspace
//! that needs a system call Rust's standard library does not offer:
//! [`RecordLock`], the `fcntl` lock the classic app marks a running instance with.
//! And [`OutputCapture`], which keeps what the core prints on its own off the
//! user's terminal (it has to be set up before the core is loaded), and
//! [`peer_uid`], the `SO_PEERCRED` of a local socket, and [`kill_group`] with
//! [`wait_exited`], for ending a user's script with all it started.

mod inotify;
mod output;
mod peer;
mod process;
mod record_lock;
mod runtime;
mod symbols;

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fmt;
use std::path::Path;

pub use inotify::{FolderWatch, WatchEvent, WatchWaker};
pub use output::OutputCapture;
pub use peer::{own_uid, peer_uid};
pub use process::{kill_group, wait_exited};
pub use record_lock::{RecordLock, RecordLockError};
pub use runtime::{parse_rts_override, Runtime, RtsOptions, RTS_OVERRIDE_VAR};

/// What can go wrong at this level. Errors reported *by* the core arrive as
/// JSON in the returned strings and are not interpreted here.
#[derive(Debug)]
pub enum FfiError {
    /// The library, or one of the libraries it needs, could not be loaded.
    Load(String),
    /// The library does not export a function this binding requires.
    MissingSymbol(&'static str),
    /// A second, different library was requested in the same process.
    AlreadyLoaded,
    /// An argument contained a NUL byte and cannot be passed as a C string.
    NulInArgument,
    /// The core returned a null pointer where a string was expected.
    NullResult(&'static str),
    /// The installed core is older than the function asked for.
    Unsupported(&'static str),
    /// A local file could not be read by the core; the core's own message.
    File(String),
}

impl fmt::Display for FfiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(reason) => write!(f, "cannot load the chat core: {reason}"),
            Self::MissingSymbol(name) => write!(f, "the chat core does not export `{name}`"),
            Self::AlreadyLoaded => f.write_str("another chat core is already loaded in this process"),
            Self::NulInArgument => f.write_str("text passed to the chat core contains a NUL byte"),
            Self::NullResult(name) => write!(f, "`{name}` returned nothing"),
            Self::Unsupported(name) => write!(f, "this version of the chat core has no `{name}`"),
            Self::File(reason) => write!(f, "cannot read the file: {reason}"),
        }
    }
}

impl std::error::Error for FfiError {}

/// The result of opening (and, if allowed, migrating) a database.
#[derive(Debug)]
pub struct Opened {
    /// The core's migration report, a JSON object tagged by `type`
    /// (`ok`, `errorNotADatabase`, `errorMigration`, ...).
    pub report: String,
    /// Present only when the report is `ok`.
    pub core: Option<Core>,
}

/// One open chat database with its running chat controller.
///
/// Commands may be sent from any thread; events are read with
/// [`Core::receive`], normally by one dedicated thread.
pub struct Core {
    runtime: &'static Runtime,
    controller: *mut c_void,
}

// SAFETY: the controller is a GHC stable pointer. The Haskell side is written
// for concurrent calls from foreign threads (the mobile and desktop apps send
// commands and receive events on different threads), and the pointer itself is
// never dereferenced on the Rust side.
unsafe impl Send for Core {}
// SAFETY: as above; `&Core` only ever passes the pointer by value to the core.
unsafe impl Sync for Core {}

impl fmt::Debug for Core {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Core").finish_non_exhaustive()
    }
}

impl Runtime {
    /// Opens the database files `<prefix>_chat.db` and `<prefix>_agent.db`.
    ///
    /// `key` is the database passphrase (empty for an unencrypted database) and
    /// `confirm` says what the core may do about pending migrations: `error`
    /// (nothing, report them), `yesUp` or `yesUpDown`.
    pub fn open(&'static self, prefix: &Path, key: &str, confirm: &str) -> Result<Opened, FfiError> {
        let prefix = c_string(&prefix.to_string_lossy())?;
        let key = c_string(key)?;
        let confirm = c_string(confirm)?;
        let mut controller: *mut c_void = std::ptr::null_mut();
        // SAFETY: the three arguments are valid NUL-terminated strings that
        // outlive the call, and `controller` is a valid place for one pointer.
        let raw = unsafe {
            (self.symbols.migrate_init)(prefix.as_ptr(), key.as_ptr(), confirm.as_ptr(), &mut controller)
        };
        // The key is not left in freed memory.
        let mut key = key.into_bytes_with_nul();
        key.fill(0);
        std::hint::black_box(&mut key);
        let report = self.take_string(raw, "chat_migrate_init")?;
        let core = (!controller.is_null()).then_some(Core { runtime: self, controller });
        Ok(Opened { report, core })
    }

    /// Parses message markdown; returns `{"formattedText": [...]}` or `{}`.
    pub fn parse_markdown(&self, text: &str) -> Result<String, FfiError> {
        let text = c_string(text)?;
        // SAFETY: a valid NUL-terminated string that outlives the call.
        let raw = unsafe { (self.symbols.parse_markdown)(text.as_ptr()) };
        self.take_string(raw, "chat_parse_markdown")
    }

    /// Parses an SMP / XFTP server address; returns JSON.
    pub fn parse_server(&self, address: &str) -> Result<String, FfiError> {
        let address = c_string(address)?;
        // SAFETY: a valid NUL-terminated string that outlives the call.
        let raw = unsafe { (self.symbols.parse_server)(address.as_ptr()) };
        self.take_string(raw, "chat_parse_server")
    }

    /// The hash the core stores for a hidden profile's password.
    pub fn password_hash(&self, password: &str, salt: &str) -> Result<String, FfiError> {
        let password = c_string(password)?;
        let salt = c_string(salt)?;
        // SAFETY: two valid NUL-terminated strings that outlive the call.
        let raw = unsafe { (self.symbols.password_hash)(password.as_ptr(), salt.as_ptr()) };
        self.take_string(raw, "chat_password_hash")
    }

    /// A display name with the characters the core does not allow removed.
    pub fn valid_name(&self, name: &str) -> Result<String, FfiError> {
        let name = c_string(name)?;
        // SAFETY: a valid NUL-terminated string that outlives the call.
        let raw = unsafe { (self.symbols.valid_name)(name.as_ptr()) };
        self.take_string(raw, "chat_valid_name")
    }

    /// Decrypts a locally encrypted file and returns its bytes.
    pub fn read_file(&self, path: &Path, key: &str, nonce: &str) -> Result<Vec<u8>, FfiError> {
        let path = c_string(&path.to_string_lossy())?;
        let key = c_string(key)?;
        let nonce = c_string(nonce)?;
        // SAFETY: three valid NUL-terminated strings that outlive the call.
        let raw = unsafe { (self.symbols.read_file)(path.as_ptr(), key.as_ptr(), nonce.as_ptr()) };
        if raw.is_null() {
            return Err(FfiError::NullResult("chat_read_file"));
        }
        // SAFETY: the core documents the buffer as: one status byte; then, for
        // status 0, a native-endian u32 length followed by that many bytes, and
        // for any other status a NUL-terminated message. Only those bytes are
        // read, and the buffer is freed exactly once, after the last read.
        unsafe {
            let status = *raw;
            let result = if status == 0 {
                let mut length = [0u8; 4];
                std::ptr::copy_nonoverlapping(raw.add(1), length.as_mut_ptr(), 4);
                let length = u32::from_ne_bytes(length) as usize;
                Ok(std::slice::from_raw_parts(raw.add(5), length).to_vec())
            } else {
                let message = CStr::from_ptr(raw.add(1).cast::<c_char>());
                Err(FfiError::File(message.to_string_lossy().into_owned()))
            };
            libc::free(raw.cast::<c_void>());
            result
        }
    }

    /// Decrypts a locally encrypted file into another file.
    pub fn decrypt_file(&self, from: &Path, key: &str, nonce: &str, to: &Path) -> Result<(), FfiError> {
        let from = c_string(&from.to_string_lossy())?;
        let key = c_string(key)?;
        let nonce = c_string(nonce)?;
        let to = c_string(&to.to_string_lossy())?;
        // SAFETY: four valid NUL-terminated strings that outlive the call.
        let raw = unsafe {
            (self.symbols.decrypt_file)(from.as_ptr(), key.as_ptr(), nonce.as_ptr(), to.as_ptr())
        };
        let error = self.take_string(raw, "chat_decrypt_file")?;
        if error.is_empty() {
            Ok(())
        } else {
            Err(FfiError::File(error))
        }
    }

    /// Copies a string returned by the core and releases the original.
    fn take_string(&self, raw: *mut c_char, function: &'static str) -> Result<String, FfiError> {
        if raw.is_null() {
            return Err(FfiError::NullResult(function));
        }
        // SAFETY: the core returns a NUL-terminated string allocated with
        // `malloc` and hands its ownership to the caller. It is read once and
        // freed once, here, and the pointer is not used afterwards.
        unsafe {
            let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
            libc::free(raw.cast::<c_void>());
            Ok(text)
        }
    }
}

impl Core {
    /// The runtime this core belongs to, for the functions that need no database.
    pub fn runtime(&self) -> &'static Runtime {
        self.runtime
    }

    /// Runs one command and returns its response:
    /// `{"result": {...}}` or `{"error": {...}}`. Blocks until the core answers.
    pub fn send(&self, command: &str) -> Result<String, FfiError> {
        let command = c_string(command)?;
        // SAFETY: a live controller and a valid NUL-terminated string that
        // outlives the call.
        let raw = unsafe { (self.runtime.symbols.send_cmd)(self.controller, command.as_ptr()) };
        // Some commands carry keys or passwords: the copy is not left in
        // freed memory.
        let mut command = command.into_bytes_with_nul();
        command.fill(0);
        std::hint::black_box(&mut command);
        self.runtime.take_string(raw, "chat_send_cmd")
    }

    /// Waits up to `micros` microseconds for the next event.
    /// `None` means nothing arrived in that time.
    pub fn receive(&self, micros: i32) -> Result<Option<String>, FfiError> {
        // SAFETY: a live controller; the wait is a plain integer.
        let raw = unsafe { (self.runtime.symbols.recv_msg_wait)(self.controller, micros as c_int) };
        let event = self.runtime.take_string(raw, "chat_recv_msg_wait")?;
        Ok((!event.is_empty()).then_some(event))
    }

    /// Encrypts a file for local storage; returns JSON with the key and nonce.
    pub fn encrypt_file(&self, from: &Path, to: &Path) -> Result<String, FfiError> {
        let from = c_string(&from.to_string_lossy())?;
        let to = c_string(&to.to_string_lossy())?;
        // SAFETY: a live controller and two valid NUL-terminated strings.
        let raw = unsafe {
            (self.runtime.symbols.encrypt_file)(self.controller, from.as_ptr(), to.as_ptr())
        };
        self.runtime.take_string(raw, "chat_encrypt_file")
    }

    /// Writes bytes to an encrypted local file; returns JSON with the key and nonce.
    pub fn write_file(&self, path: &Path, data: &[u8]) -> Result<String, FfiError> {
        let path = c_string(&path.to_string_lossy())?;
        let length = c_int::try_from(data.len()).map_err(|_| FfiError::File("the data is too large".into()))?;
        // SAFETY: a live controller, a valid NUL-terminated string, and a
        // pointer to `length` readable bytes that outlive the call.
        let raw = unsafe {
            (self.runtime.symbols.write_file)(self.controller, path.as_ptr(), data.as_ptr(), length)
        };
        self.runtime.take_string(raw, "chat_write_file")
    }

    /// Closes the database files. The core stays usable for `reopen_store`.
    pub fn close_store(&self) -> Result<(), FfiError> {
        // SAFETY: a live controller.
        let raw = unsafe { (self.runtime.symbols.close_store)(self.controller) };
        let error = self.runtime.take_string(raw, "chat_close_store")?;
        if error.is_empty() {
            Ok(())
        } else {
            Err(FfiError::File(error))
        }
    }
}

fn c_string(text: &str) -> Result<CString, FfiError> {
    CString::new(text).map_err(|_| FfiError::NulInArgument)
}
