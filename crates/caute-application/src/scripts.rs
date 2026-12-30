//! The user's own scripts on the text being written: which files of the
//! scripts folder are offered and under what names ([`offered`]), what a
//! run's output becomes ([`read_result`]), where the result may be put when
//! the text changed meanwhile ([`still_at`]), and the one run at a time
//! ([`ScriptDesk`]).
//!
//! Only the user starts a script. Nothing here (or anywhere) starts one for
//! a message, and nothing sends what a script printed.

use std::ffi::{OsStr, OsString};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use caute_domain::sanitize;

use crate::ports::{RunningScript, ScriptEnd, ScriptFile, ScriptLimits, ScriptProblem, ScriptRunner};

/// A file of the scripts folder, as it is shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// The file name, without its extension when that tells it apart.
    pub name: String,
    pub file: OsString,
    /// Why it cannot be run; `None` when it can.
    pub problem: Option<ScriptProblem>,
}

/// Extensions of files that are meant to be run. A file with another one
/// (`words.txt`, `rules.sed`) is taken for something a script uses, and its
/// missing right to run is not worth a word.
const SCRIPT_EXTENSIONS: [&str; 12] = ["sh", "bash", "zsh", "fish", "py", "pl", "rb", "js", "ts", "lua", "php", "tcl"];

/// Hidden files and what editors leave behind.
fn is_skipped(file: &OsStr) -> bool {
    let name = file.to_string_lossy().to_lowercase();
    let left_behind = ["~", ".bak", ".orig", ".old", ".tmp", ".swp"].iter().any(|end| name.ends_with(end));
    left_behind || name.starts_with('.') || (name.starts_with('#') && name.ends_with('#'))
}

fn looks_like_a_script(file: &OsStr) -> bool {
    match Path::new(file).extension() {
        None => true,
        Some(extension) => SCRIPT_EXTENSIONS.iter().any(|known| extension.eq_ignore_ascii_case(known)),
    }
}

/// The files to show, in the order of their names: those that can be run,
/// and those that were probably meant to be but cannot.
pub fn offered(files: Vec<ScriptFile>) -> Vec<Script> {
    let mut files: Vec<ScriptFile> = files
        .into_iter()
        .filter(|found| !is_skipped(&found.file))
        .filter(|found| found.problem != Some(ScriptProblem::NotExecutable) || looks_like_a_script(&found.file))
        .collect();
    files.sort_by_cached_key(|found| (found.file.to_string_lossy().to_lowercase(), found.file.clone()));
    let stem = |file: &OsStr| Path::new(file).file_stem().unwrap_or(file).to_string_lossy().to_lowercase();
    let stems: Vec<String> = files.iter().map(|found| stem(&found.file)).collect();
    files
        .iter()
        .zip(&stems)
        .map(|(found, own)| {
            let alone = stems.iter().filter(|other| *other == own).count() == 1;
            let shown = if alone { Path::new(&found.file).file_stem().unwrap_or(&found.file) } else { &found.file };
            Script { name: shown_name(shown), file: found.file.clone(), problem: found.problem.clone() }
        })
        .collect()
}

/// A file name as it can be shown: no control or invisible characters.
pub fn shown_name(file: &OsStr) -> String {
    let name = sanitize::display_name(&file.to_string_lossy());
    if name.is_empty() { "(unnamed)".to_owned() } else { name }
}

/// Why a run gave no text to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptFailure {
    NotStarted(String),
    /// It ended with an error: its code (`None`: a signal ended it) and the
    /// first line it wrote to standard error, which may be empty.
    Failed { code: Option<i32>, said: String },
    TimedOut,
    TooMuchOutput,
    /// The output is not UTF-8 text.
    NotText,
    /// It succeeded without printing anything, for a text that was not
    /// empty. More often a mistake (or a script that only looks at the
    /// text) than the wish to delete it, so the text stays.
    Nothing,
    Cancelled,
}

/// What a run comes to: the text to put in the place of `input`.
pub fn read_result(end: ScriptEnd, input: &str) -> Result<String, ScriptFailure> {
    match end {
        ScriptEnd::Exited { code: Some(0), output, .. } => {
            let output = String::from_utf8(output).map_err(|_| ScriptFailure::NotText)?;
            let text = clean(&output, input);
            if text.is_empty() && !input.is_empty() { Err(ScriptFailure::Nothing) } else { Ok(text) }
        }
        ScriptEnd::Exited { code, errors, .. } => Err(ScriptFailure::Failed { code, said: first_line(&errors) }),
        ScriptEnd::NotStarted(why) => Err(ScriptFailure::NotStarted(why)),
        ScriptEnd::TimedOut => Err(ScriptFailure::TimedOut),
        ScriptEnd::TooMuchOutput => Err(ScriptFailure::TooMuchOutput),
        ScriptEnd::Cancelled => Err(ScriptFailure::Cancelled),
    }
}

/// Output as text for the message field, by the field's own rules for
/// pasted text: line ends are `\n`, no other control character but the tab.
/// Programs end their output with a line break; one is taken off when the
/// input had none.
fn clean(output: &str, input: &str) -> String {
    let mut text: String = output.replace("\r\n", "\n").chars().map(|ch| if ch == '\r' { '\n' } else { ch }).filter(|ch| matches!(ch, '\n' | '\t') || !ch.is_control()).collect();
    if !input.ends_with('\n') && text.ends_with('\n') {
        text.pop();
    }
    text
}

/// The longest line of a script's complaint that is shown.
const SAID: usize = 200;

fn first_line(errors: &[u8]) -> String {
    let errors = String::from_utf8_lossy(errors);
    let line = errors.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let mut line: String = line.chars().filter(|ch| !ch.is_control()).collect();
    if let Some((cut, _)) = line.char_indices().nth(SAID) {
        line.truncate(cut);
        line.push('…');
    }
    line
}

/// Where the part `range` of `before` is in the text as it is `now`, when
/// that part was not touched: the change was all after it or all before it.
pub fn still_at(before: &str, range: &Range<usize>, now: &str) -> Option<Range<usize>> {
    let part = before.get(range.clone())?;
    // Everything up to its end is as it was.
    if now.as_bytes().starts_with(&before.as_bytes()[..range.end]) && now.is_char_boundary(range.end) {
        // Nothing was given to an empty text's script; whatever was written
        // since, there is no part to find again.
        return (!part.is_empty() || now == before).then(|| range.clone());
    }
    // Everything from its start on is as it was.
    let rest = &before[range.start..];
    let start = now.len().checked_sub(rest.len()).filter(|_| !part.is_empty() && now.ends_with(rest))?;
    Some(start..start + part.len())
}

type Slot = Arc<Mutex<Option<(u64, Box<dyn RunningScript>)>>>;

fn lock(slot: &Slot) -> MutexGuard<'_, Option<(u64, Box<dyn RunningScript>)>> {
    slot.lock().unwrap_or_else(|p| p.into_inner())
}

/// Runs scripts, one at a time.
pub struct ScriptDesk {
    runner: Arc<dyn ScriptRunner>,
    /// The run in progress.
    running: Slot,
    /// Runs so far, to tell them apart.
    runs: AtomicU64,
}

impl std::fmt::Debug for ScriptDesk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptDesk").field("running", &lock(&self.running).is_some()).finish_non_exhaustive()
    }
}

impl ScriptDesk {
    pub(crate) fn new(runner: Arc<dyn ScriptRunner>) -> Self {
        Self { runner, running: Slot::default(), runs: AtomicU64::new(0) }
    }

    /// Starts a script on `text`; `reply` gets its result, on another
    /// thread. False (and nothing started) while one is still running.
    pub fn run(&self, file: &OsStr, text: String, reply: impl FnOnce(Result<String, ScriptFailure>) + Send + 'static) -> bool {
        // Held until the run is noted, so its end finds it there.
        let mut running = lock(&self.running);
        if running.is_some() {
            return false;
        }
        let id = self.runs.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::clone(&self.running);
        let input = text.clone();
        let script = self.runner.start(
            file,
            text,
            ScriptLimits::default(),
            Box::new(move |end| {
                {
                    let mut running = lock(&slot);
                    // After a cancel another run may be there already.
                    if running.as_ref().is_some_and(|(current, _)| *current == id) {
                        *running = None;
                    }
                }
                reply(read_result(end, &input));
            }),
        );
        *running = Some((id, script));
        true
    }

    /// Stops the running script and all it started. The next one can start
    /// at once. False when none was running.
    pub fn cancel(&self) -> bool {
        match lock(&self.running).take() {
            Some((_, script)) => {
                script.cancel();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(file: &str, problem: Option<ScriptProblem>) -> ScriptFile {
        ScriptFile { file: file.into(), problem }
    }

    fn names(files: &[&str]) -> Vec<String> {
        offered(files.iter().map(|file| found(file, None)).collect()).into_iter().map(|script| script.name).collect()
    }

    fn ok(output: &[u8]) -> ScriptEnd {
        ScriptEnd::Exited { code: Some(0), output: output.to_vec(), errors: Vec::new() }
    }

    #[test]
    fn names_lose_the_extension_unless_two_would_be_the_same() {
        assert_eq!(names(&["upper.sh", "Fix.py", "reflow"]), ["Fix", "reflow", "upper"]);
        assert_eq!(names(&["fix.sh", "fix.py", "up"]), ["fix.py", "fix.sh", "up"]);
        assert_eq!(names(&["fix", "Fix.py"]), ["fix", "Fix.py"], "they differ in case only");
    }

    #[test]
    fn hidden_files_and_backups_are_not_offered() {
        assert_eq!(names(&[".hidden", "a.sh~", "b.bak", "B.BAK", "#c#", "d.sh.swp", "e"]), ["e"]);
    }

    #[test]
    fn only_what_looks_like_a_script_is_said_to_be_not_executable() {
        let not = Some(ScriptProblem::NotExecutable);
        let shown = offered(vec![found("fix.sh", not.clone()), found("words.txt", not.clone()), found("rules.sed", not.clone()), found("up", not)]);
        assert_eq!(shown.iter().map(|script| script.name.as_str()).collect::<Vec<_>>(), ["fix", "up"]);
        let open = offered(vec![found("words.txt", Some(ScriptProblem::WritableByOthers))]);
        assert_eq!(open.len(), 1, "an executable that is refused is always mentioned");
    }

    #[test]
    fn shown_names_are_harmless() {
        assert_eq!(names(&["a\u{202E}b\n\x1b[31mc"]), ["ab [31mc"]);
        assert_eq!(names(&["\u{200B}"]), ["(unnamed)"]);
    }

    #[test]
    fn one_trailing_line_break_is_taken_off_when_the_input_had_none() {
        assert_eq!(read_result(ok(b"HI\n"), "hi"), Ok("HI".into()));
        assert_eq!(read_result(ok(b"HI\n\n"), "hi"), Ok("HI\n".into()), "exactly one");
        assert_eq!(read_result(ok(b"HI\n"), "hi\n"), Ok("HI\n".into()));
        assert_eq!(read_result(ok(b"HI"), "hi\n"), Ok("HI".into()));
        assert_eq!(read_result(ok(b"HI\r\n"), "hi"), Ok("HI".into()));
    }

    #[test]
    fn output_loses_control_characters_as_pasted_text_does() {
        assert_eq!(read_result(ok(b"a\0b\x1b[1mc\td\r\ne\rf\x7f\xc2\x85"), "x"), Ok("ab[1mc\td\ne\nf".into()));
    }

    #[test]
    fn success_without_output_keeps_the_text() {
        assert_eq!(read_result(ok(b""), "hi"), Err(ScriptFailure::Nothing));
        assert_eq!(read_result(ok(b"\n"), "hi"), Err(ScriptFailure::Nothing));
        assert_eq!(read_result(ok(b"\0"), "hi"), Err(ScriptFailure::Nothing));
        assert_eq!(read_result(ok(b""), ""), Ok(String::new()));
    }

    #[test]
    fn a_failure_says_the_first_line_of_the_errors() {
        let end = |code, errors: &[u8]| ScriptEnd::Exited { code, output: b"ignored".to_vec(), errors: errors.to_vec() };
        let failed = |code, said: &str| Err(ScriptFailure::Failed { code, said: said.into() });
        assert_eq!(read_result(end(Some(2), b"\n  no \x1bword list\nmore\n"), "x"), failed(Some(2), "no word list"));
        assert_eq!(read_result(end(None, b""), "x"), failed(None, ""));
        let long = read_result(end(Some(1), "ж".repeat(500).as_bytes()), "x");
        assert_eq!(long, failed(Some(1), &format!("{}…", "ж".repeat(SAID))));
        assert_eq!(read_result(ok(b"\xff\xfe"), "x"), Err(ScriptFailure::NotText));
    }

    #[test]
    fn an_untouched_part_is_found_again() {
        let before = "one two three";
        let two = 4..7;
        assert_eq!(still_at(before, &two, before), Some(4..7));
        assert_eq!(still_at(before, &two, "one two three four"), Some(4..7), "changed after it");
        assert_eq!(still_at(before, &two, "one two"), Some(4..7));
        assert_eq!(still_at(before, &two, "number one two three"), Some(11..14), "changed before it");
        assert_eq!(still_at(before, &two, "two three"), Some(0..3));
        assert_eq!(still_at(before, &two, "one tw three"), None);
        assert_eq!(still_at(before, &two, "One two Three"), None, "changed on both sides: not certain");
        assert_eq!(still_at(before, &two, ""), None);
        assert_eq!(still_at("whole", &(0..5), "whole and more"), Some(0..5));
        assert_eq!(still_at("whole", &(0..5), "the whole"), Some(4..9));
    }

    #[test]
    fn an_empty_part_is_only_found_in_the_same_text() {
        assert_eq!(still_at("", &(0..0), ""), Some(0..0));
        assert_eq!(still_at("", &(0..0), "typed since"), None);
    }

    #[test]
    fn a_part_is_never_found_inside_a_letter() {
        // "é" as one letter against "e" with a combining accent, and a
        // shared first byte (0xD0) of two Cyrillic letters.
        assert_eq!(still_at("жд", &(0..2), "ид"), None);
        assert_eq!(still_at("aж", &(0..1), "aи"), Some(0..1));
    }
}
