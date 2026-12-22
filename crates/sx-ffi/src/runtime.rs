//! Loading the library and starting the Haskell runtime, once per process.

use std::ffi::{c_char, c_int, CString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_NOW};

use crate::symbols::Symbols;
use crate::FfiError;

/// Memory settings of the Haskell runtime. They cannot be changed after start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtsOptions {
    /// Size of the area new values are allocated in, in megabytes (`-A`).
    /// Larger means fewer collections and more memory held.
    pub allocation_area_mb: u32,
    /// Suggested heap size in megabytes (`-H`); 0 leaves it to the runtime.
    pub heap_mb: u32,
    /// Use the concurrent, non-moving collector (`-xn`): shorter pauses.
    pub nonmoving_gc: bool,
}

impl RtsOptions {
    /// What the official desktop and mobile apps start the core with.
    pub const CLASSIC: Self = Self { allocation_area_mb: 64, heap_mb: 64, nonmoving_gc: true };

    #[cfg(test)]
    fn arguments(&self) -> Vec<String> {
        self.arguments_with(&[])
    }

    /// The arguments, with `extra` (from [`parse_rts_override`]) after the
    /// options above, so they win where they overlap.
    fn arguments_with(&self, extra: &[String]) -> Vec<String> {
        let mut arguments = vec!["simplex".to_owned(), "+RTS".to_owned()];
        arguments.push(format!("-A{}m", self.allocation_area_mb.max(1)));
        if self.heap_mb > 0 {
            arguments.push(format!("-H{}m", self.heap_mb));
        }
        if self.nonmoving_gc {
            arguments.push("-xn".to_owned());
        }
        arguments.extend(extra.iter().cloned());
        // The program, not the Haskell runtime, decides what Ctrl+C does.
        arguments.push("--install-signal-handlers=no".to_owned());
        arguments
    }
}

impl Default for RtsOptions {
    fn default() -> Self {
        Self::CLASSIC
    }
}

/// The loaded core library with its Haskell runtime started.
///
/// There is one per process and it lives until the process ends: a Haskell
/// runtime cannot be started twice, and unloading the library is not supported.
pub struct Runtime {
    pub(crate) symbols: Symbols,
    path: PathBuf,
    // Kept so the library is never unloaded while function pointers exist.
    _library: Library,
}

impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runtime").field("path", &self.path).finish_non_exhaustive()
    }
}

/// The environment variable that adds runtime options, for measuring and
/// trying (`SIMPLEX_LITE_RTS="-V0 -I0"`); see [`parse_rts_override`].
pub const RTS_OVERRIDE_VAR: &str = "SIMPLEX_LITE_RTS";

/// Reads [`RTS_OVERRIDE_VAR`] strictly: white-space separated options, each
/// one of `-V<seconds>` (timer tick; `-V0` no ticks), `-I<seconds>` (idle
/// collection delay; `-I0` none), `-C<seconds>` (context switch interval),
/// `-A<n>m` / `-H<n>m` (allocation area, heap hint). Anything else is
/// refused, so the variable cannot pass arbitrary runtime flags (such as
/// ones that write files) into the process.
pub fn parse_rts_override(text: &str) -> Result<Vec<String>, String> {
    let seconds = |value: &str| {
        let mut parts = value.splitn(2, '.');
        let whole = parts.next().unwrap_or("");
        let fraction = parts.next();
        !whole.is_empty()
            && whole.len() <= 4
            && whole.bytes().all(|b| b.is_ascii_digit())
            && fraction.is_none_or(|f| !f.is_empty() && f.len() <= 6 && f.bytes().all(|b| b.is_ascii_digit()))
    };
    let megabytes = |value: &str| {
        value.strip_suffix('m').is_some_and(|n| !n.is_empty() && n.len() <= 5 && n.bytes().all(|b| b.is_ascii_digit()))
    };
    text.split_whitespace()
        .map(|option| {
            let ok = match option.get(..2) {
                Some("-V" | "-I" | "-C") => seconds(&option[2..]),
                Some("-A" | "-H") => megabytes(&option[2..]),
                _ => false,
            };
            if ok {
                Ok(option.to_owned())
            } else {
                Err(format!("{RTS_OVERRIDE_VAR}: {option:?} is not allowed (only -V, -I, -C with seconds, -A, -H with <n>m)"))
            }
        })
        .collect()
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static LOADING: Mutex<()> = Mutex::new(());

impl Runtime {
    /// Loads the core from `path` and starts its runtime, or returns the one
    /// already loaded from the same path. The options take effect only on the
    /// first call.
    pub fn load(path: &Path, options: &RtsOptions) -> Result<&'static Self, FfiError> {
        let _guard = LOADING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(runtime) = RUNTIME.get() {
            return if runtime.path == path { Ok(runtime) } else { Err(FfiError::AlreadyLoaded) };
        }
        // SAFETY: loading runs the initialisers of the core and of the Haskell
        // libraries beside it; they are the vendor's libraries and are trusted
        // exactly as the official app trusts them. `RTLD_GLOBAL` lets those
        // libraries resolve each other's symbols.
        let library = unsafe { Library::open(Some(path), RTLD_NOW | RTLD_GLOBAL) }
            .map_err(|error| FfiError::Load(format!("{}: {error}", path.display())))?;
        let symbols = Symbols::resolve(&library)?;
        let extra = match std::env::var(RTS_OVERRIDE_VAR) {
            Ok(text) => parse_rts_override(&text).map_err(FfiError::Load)?,
            Err(_) => Vec::new(),
        };
        start_haskell(&symbols, options, &extra);
        Ok(RUNTIME.get_or_init(|| Self { symbols, path: path.to_owned(), _library: library }))
    }

    /// The file the core was loaded from.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn start_haskell(symbols: &Symbols, options: &RtsOptions, extra: &[String]) {
    // The runtime keeps the argument vector, so it is leaked on purpose: a few
    // short strings, once per process.
    let arguments: Vec<*mut c_char> = options
        .arguments_with(extra)
        .into_iter()
        .map(|argument| CString::new(argument).expect("runtime options have no NUL").into_raw())
        .chain(std::iter::once(std::ptr::null_mut()))
        .collect();
    let mut count = (arguments.len() - 1) as c_int;
    let mut vector: *mut *mut c_char = Box::leak(arguments.into_boxed_slice()).as_mut_ptr();
    // SAFETY: `count` and `vector` describe a NULL-terminated array of valid C
    // strings that lives for the rest of the process, as `hs_init` requires.
    // `Runtime::load` holds a lock and stores the result in a `OnceLock`, so
    // this runs at most once per process.
    unsafe { (symbols.hs_init_with_rtsopts)(&mut count, &mut vector) };
}

#[cfg(test)]
mod tests {
    use super::{parse_rts_override, RtsOptions};

    #[test]
    fn the_override_is_parsed_strictly() {
        assert_eq!(parse_rts_override(" -V0  -I0.3 -C0.02 -A16m -H0m ").unwrap(), ["-V0", "-I0.3", "-C0.02", "-A16m", "-H0m"]);
        assert_eq!(parse_rts_override("").unwrap(), Vec::<String>::new());
        for bad in ["-V", "-V.5", "-V1.", "-Vx", "-I-1", "-A16", "-A16g", "-N4", "-xn", "-ol/tmp/x", "-V0;rm", "+RTS", "-RTS", "-h"] {
            assert!(parse_rts_override(bad).is_err(), "{bad} was accepted");
        }
        let options = RtsOptions::CLASSIC.arguments_with(&["-V0".to_owned()]);
        assert_eq!(options, ["simplex", "+RTS", "-A64m", "-H64m", "-xn", "-V0", "--install-signal-handlers=no"]);
    }

    #[test]
    fn classic_options_match_the_official_apps() {
        assert_eq!(
            RtsOptions::CLASSIC.arguments(),
            ["simplex", "+RTS", "-A64m", "-H64m", "-xn", "--install-signal-handlers=no"]
        );
    }

    #[test]
    fn heap_hint_and_collector_are_optional() {
        let options = RtsOptions { allocation_area_mb: 4, heap_mb: 0, nonmoving_gc: false };
        assert_eq!(options.arguments(), ["simplex", "+RTS", "-A4m", "--install-signal-handlers=no"]);
    }
}
