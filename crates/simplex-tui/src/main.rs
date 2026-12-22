//! The terminal front end of the lightweight SimpleX Chat client.
//!
//! This file is the composition root: the only place that chooses what
//! stands behind the application's ports. Everything else draws view models
//! and turns keys into intents, whatever the backend is.

#[cfg(feature = "demo")]
mod demo;
mod keys;
mod run;
mod terminal;
mod theme;
mod ui;
mod wrap;

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use sx_application::{App, Ports};
use sx_wiring::CoreOutput;

const USAGE: &str = "\
simplex-tui - SimpleX Chat in the terminal

Usage: simplex-tui [OPTIONS]

Options:
  --demo             Run on built-in demo data (passphrase: demo); nothing is read or
                     written, no chat core is loaded
  --data-dir <DIR>   Folder with the chat databases (default: $XDG_DATA_HOME/simplex,
                     that is ~/.local/share/simplex - the data of the SimpleX desktop app)
  --core-lib <FILE>  Path of libsimplex.so, the chat core (default: $SIMPLEX_LIB, then
                     /opt/simplex/lib/app/resources/libsimplex.so of the installed app)
  --no-mouse         Leave the mouse to the terminal (its own text selection works then)
  --no-color         No colours, only bold, dim and reverse (also when NO_COLOR is set)
  -V, --version      Show the version
  -h, --help         Show this text

Where things are kept:
  Chats      the databases simplex_v1_chat.db and simplex_v1_agent.db and the folder
             simplex_v1_files (sent and received files), in the data folder. This is
             the data of the SimpleX desktop app; the two programs cannot run on it
             at the same time, and this one refuses to start while the other runs.
  Settings   of this program: $XDG_CONFIG_HOME/simplex-lite/preferences.properties
             (~/.config/simplex-lite/). The network settings of the desktop app
             ($XDG_CONFIG_HOME/simplex/settings.properties) are read, never written,
             and only when the default data folder is used.
  Core log   what the chat core prints on its own is kept off the screen, in
             $XDG_STATE_HOME/simplex-lite/core.log (~/.local/state/simplex-lite/).
  With --data-dir nothing of the desktop app is read or written.

A terminal of at least 20 columns and 7 rows is needed. Press F1 inside the program
for the keys.";

const VERSION: &str = concat!("simplex-tui ", env!("CARGO_PKG_VERSION"));

/// What was asked for on the command line.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    demo: bool,
    data_dir: Option<PathBuf>,
    core_lib: Option<PathBuf>,
    no_mouse: bool,
    no_color: bool,
    version: bool,
    help: bool,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().map(PathBuf::from).ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--demo" => parsed.demo = true,
            "--data-dir" => parsed.data_dir = Some(value("--data-dir")?),
            "--core-lib" => parsed.core_lib = Some(value("--core-lib")?),
            "--no-mouse" => parsed.no_mouse = true,
            "--no-color" | "--no-colour" => parsed.no_color = true,
            "-V" | "--version" => parsed.version = true,
            "-h" | "--help" => parsed.help = true,
            other => match other.split_once('=') {
                Some(("--data-dir", dir)) => parsed.data_dir = Some(dir.into()),
                Some(("--core-lib", file)) => parsed.core_lib = Some(file.into()),
                _ => return Err(format!("unknown option: {other}")),
            },
        }
    }
    Ok(parsed)
}

/// The real backend: the chat core and this system's adapters, chosen in
/// `sx-wiring`, the composition root shared with the window front end.
fn build_ports(args: &Args, output: &CoreOutput) -> Result<Ports, String> {
    let options = sx_wiring::Options { data_dir: args.data_dir.clone(), core_lib: args.core_lib.clone() };
    sx_wiring::build(&options, Some(sx_wiring::terminal_clipboard(output)))
}

/// Local time minus UTC in minutes, asked from the system's `date`, which
/// knows the time zone rules. UTC when it cannot be found out.
fn local_offset_minutes() -> i32 {
    let output = Command::new("date").arg("+%z").output().ok();
    let text = output.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned()).unwrap_or_default();
    parse_offset(&text).unwrap_or(0)
}

/// `+0130` -> 90, `-0500` -> -300.
fn parse_offset(text: &str) -> Option<i32> {
    let sign = match text.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let hours: i32 = text.get(1..3)?.parse().ok()?;
    let minutes: i32 = text.get(3..5)?.parse().ok()?;
    Some(sign * (hours * 60 + minutes))
}

/// Why the program cannot draw here, if it cannot.
fn terminal_problem(stdin_is_terminal: bool, stdout_is_terminal: bool, term: &str) -> Option<String> {
    if !stdin_is_terminal || !stdout_is_terminal {
        return Some(
            "this program needs a terminal: its input and output must not be redirected.\n\
             Start it in a terminal window (try `simplex-tui --help`)."
                .to_owned(),
        );
    }
    if term.is_empty() || term == "dumb" {
        let shown = if term.is_empty() { "not set" } else { term };
        return Some(format!(
            "this terminal cannot be drawn on (TERM is {shown}).\n\
             Use a terminal that understands cursor movement, such as xterm, a Linux console or tmux."
        ));
    }
    None
}

/// The help text; a build without demo data leaves `--demo` (and its
/// continuation line) out.
fn usage() -> String {
    if cfg!(feature = "demo") {
        return USAGE.to_owned();
    }
    let mut skipping = false;
    let mut kept = Vec::new();
    for line in USAGE.lines() {
        let option = line.trim_start().starts_with('-');
        if option {
            skipping = line.trim_start().starts_with("--demo");
        } else if line.trim().is_empty() || !line.starts_with("    ") {
            skipping = false;
        }
        if !skipping {
            kept.push(line);
        }
    }
    kept.join("\n")
}

/// The demo's ports; a build without demo data has none.
fn demo_ports() -> Ports {
    #[cfg(feature = "demo")]
    return demo::start();
    #[cfg(not(feature = "demo"))]
    unreachable!("--demo is refused before this in a build without demo data")
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(problem) => {
            eprintln!("simplex-tui: {problem}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };
    if args.help {
        println!("{}", usage());
        return ExitCode::SUCCESS;
    }
    if args.version {
        println!("{VERSION}");
        return ExitCode::SUCCESS;
    }
    if args.demo && !cfg!(feature = "demo") {
        eprintln!("simplex-tui: this build has no demo data; build with --features demo");
        return ExitCode::from(2);
    }
    // Before anything is loaded or locked: this program draws on a terminal.
    let term = std::env::var("TERM").unwrap_or_default();
    if let Some(problem) = terminal_problem(std::io::stdin().is_terminal(), std::io::stdout().is_terminal(), &term) {
        eprintln!("simplex-tui: {problem}");
        return ExitCode::from(2);
    }
    // https://no-color.org: any non-empty value switches colours off.
    theme::set_monochrome(args.no_color || std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()));
    // The chat core prints on its own now and then, which would scroll the
    // interface. From here on its output goes to a log file, and this
    // program writes to the terminal through `output` only (`println!` and
    // `eprintln!` would end up in the log). The demo loads no core.
    let output = if args.demo { CoreOutput::direct() } else { sx_wiring::capture_core_output() };
    let ports = if args.demo { Ok(demo_ports()) } else { build_ports(&args, &output) };
    let ports = match ports {
        Ok(ports) => ports,
        Err(problem) => {
            output.say(&format!("simplex-tui: {problem}"));
            return ExitCode::from(2);
        }
    };
    let app = App::new(ports);
    let outcome = run::run(&app, local_offset_minutes(), !args.no_mouse, &|| output.terminal_out());
    // The terminal is the user's again here; closing the database may take a moment.
    app.shutdown();
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            output.say(&format!("simplex-tui: the terminal could not be used: {error}"));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        parse_args(list.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn options_are_parsed_in_both_spellings() {
        let parsed = args(&["--demo", "--data-dir", "/tmp/d", "--core-lib=/opt/lib.so"]).unwrap();
        assert!(parsed.demo && !parsed.help);
        assert_eq!(parsed.data_dir, Some("/tmp/d".into()));
        assert_eq!(parsed.core_lib, Some("/opt/lib.so".into()));
        assert!(args(&["--data-dir"]).unwrap_err().contains("needs a value"));
        assert!(args(&["--frobnicate"]).unwrap_err().contains("unknown option"));
        assert!(args(&["-h"]).unwrap().help);
        let flags = args(&["--version", "--no-mouse", "--no-color"]).unwrap();
        assert!(flags.version && flags.no_mouse && flags.no_color);
        assert!(args(&["-V"]).unwrap().version);
    }

    #[test]
    fn the_help_without_demo_data_leaves_the_demo_out() {
        let help = usage();
        assert_eq!(help.contains("--demo"), cfg!(feature = "demo"));
        assert!(help.contains("--data-dir") && help.contains("--core-lib") && help.contains("Where things are kept"));
    }

    #[test]
    fn the_help_says_where_everything_is() {
        for needed in ["--data-dir", "--core-lib", "--demo", "--version", "~/.local/share/simplex", "~/.config/simplex-lite", "$SIMPLEX_LIB", "demo"] {
            assert!(USAGE.contains(needed), "the help does not mention {needed}");
        }
        assert!(USAGE.lines().all(|line| line.chars().count() <= 90), "the help fits a terminal");
        assert!(VERSION.starts_with("simplex-tui 0."));
    }

    #[test]
    fn a_terminal_that_cannot_be_drawn_on_is_refused_with_words() {
        assert!(terminal_problem(true, true, "xterm-256color").is_none());
        assert!(terminal_problem(true, true, "dumb").unwrap().contains("TERM is dumb"));
        assert!(terminal_problem(true, true, "").unwrap().contains("not set"));
        assert!(terminal_problem(false, true, "xterm").unwrap().contains("needs a terminal"));
        assert!(terminal_problem(true, false, "xterm").unwrap().contains("redirected"));
    }

    #[test]
    fn a_missing_core_library_is_explained() {
        let asked = args(&["--data-dir", "/tmp/x", "--core-lib", "/nonexistent/libsimplex.so"]).unwrap();
        let problem = build_ports(&asked, &CoreOutput::direct()).unwrap_err();
        assert!(problem.contains("/nonexistent/libsimplex.so") && problem.contains("--core-lib"));
    }

    #[test]
    fn time_zone_offsets() {
        assert_eq!(parse_offset("+0130"), Some(90));
        assert_eq!(parse_offset("-0500"), Some(-300));
        assert_eq!(parse_offset("UTC"), None);
    }
}
