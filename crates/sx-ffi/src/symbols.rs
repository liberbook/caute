//! The C functions of the core, looked up once when the library is loaded.

use std::ffi::{c_char, c_int, c_void};

use libloading::os::unix::Library;

use crate::FfiError;

type Controller = *mut c_void;
type Text = *const c_char;
type Owned = *mut c_char;

/// Prototypes as declared in the core's own header
/// (`packages/simplex-chat-nodejs/cpp/simplex.h` in the SimpleX sources).
pub(crate) struct Symbols {
    pub hs_init_with_rtsopts: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char),
    pub migrate_init: unsafe extern "C" fn(Text, Text, Text, *mut Controller) -> Owned,
    pub close_store: unsafe extern "C" fn(Controller) -> Owned,
    pub send_cmd: unsafe extern "C" fn(Controller, Text) -> Owned,
    pub recv_msg_wait: unsafe extern "C" fn(Controller, c_int) -> Owned,
    pub parse_markdown: unsafe extern "C" fn(Text) -> Owned,
    pub parse_server: unsafe extern "C" fn(Text) -> Owned,
    pub password_hash: unsafe extern "C" fn(Text, Text) -> Owned,
    pub valid_name: unsafe extern "C" fn(Text) -> Owned,
    pub write_file: unsafe extern "C" fn(Controller, Text, *const u8, c_int) -> Owned,
    pub read_file: unsafe extern "C" fn(Text, Text, Text) -> *mut u8,
    pub encrypt_file: unsafe extern "C" fn(Controller, Text, Text) -> Owned,
    pub decrypt_file: unsafe extern "C" fn(Text, Text, Text, Text) -> Owned,
}

impl Symbols {
    pub(crate) fn resolve(library: &Library) -> Result<Self, FfiError> {
        Ok(Self {
            hs_init_with_rtsopts: lookup(library, "hs_init_with_rtsopts")?,
            migrate_init: lookup(library, "chat_migrate_init")?,
            close_store: lookup(library, "chat_close_store")?,
            send_cmd: lookup(library, "chat_send_cmd")?,
            recv_msg_wait: lookup(library, "chat_recv_msg_wait")?,
            parse_markdown: lookup(library, "chat_parse_markdown")?,
            parse_server: lookup(library, "chat_parse_server")?,
            password_hash: lookup(library, "chat_password_hash")?,
            valid_name: lookup(library, "chat_valid_name")?,
            write_file: lookup(library, "chat_write_file")?,
            read_file: lookup(library, "chat_read_file")?,
            encrypt_file: lookup(library, "chat_encrypt_file")?,
            decrypt_file: lookup(library, "chat_decrypt_file")?,
        })
    }
}

/// Finds one function. The search covers the library and everything it
/// depends on, which is how `hs_init_with_rtsopts` (defined in the Haskell
/// runtime library next to the core) is found.
fn lookup<F: Copy>(library: &Library, name: &'static str) -> Result<F, FfiError> {
    // SAFETY: `F` is always one of the function-pointer types of `Symbols`,
    // each written from the core's C header, so the symbol has that type. The
    // library is never unloaded (see `Runtime`), so the pointer stays valid.
    unsafe {
        library
            .get::<F>(name.as_bytes())
            .map(|symbol| *symbol)
            .map_err(|_| FfiError::MissingSymbol(name))
    }
}
