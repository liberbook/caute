//! The command line.

use std::path::PathBuf;
use std::time::Duration;

use crate::script::{Step, SHOWABLE};

pub const USAGE: &str = "\
simplex-lite - SimpleX Chat in a window

Usage: simplex-lite [OPTIONS]

Options:
  --demo               Run on built-in demo data (passphrase: demo); nothing is read or written
  --data-dir <DIR>     Folder with the chat databases (default: ~/.local/share/simplex)
  --core-lib <FILE>    Path of libsimplex.so (default: $SIMPLEX_LIB, then the installed app's)
  --theme light|dark   Colours (default: what was chosen last, else light)
  --style normal|minimal|bubbles
                       Interface style for this run (default: the setting, else normal)
  --keys standard|vim  Key mode for this run (default: the setting, else standard)
  --size <W>x<H>       Size of the window in logical pixels (default: 1100x720)
  --scale <FACTOR>     Display scale for --render and --bench (a window takes the display's)
  --render <FILE.png>  Draw one frame into a file instead of opening a window (with --demo)
  --bench              Print paint timings without a window (with --demo)
  --passphrase-demo    With --demo: type the passphrase by itself
  --open-chat <NAME>   Open the chat with this name once the chats are there
  --type <TEXT>        Put text into the message field
  --send               Send what is in the message field
  --attach <FILE>      Attach a file to the message being written
  --show <WHAT>        Bring a part on screen (or, for receive, act on the newest file)
  --profile <NAME>     Create the first profile of a new database with this name
  --invite <FILE>      Create a one-time invitation and write its link into FILE
  --connect <LINK>     Connect through a link
  --wait-text <TEXT>   Wait until the open chat has a message with this text
  --save-files <DIR>   Save every received file of the open chat into DIR
  --wait-ms <N>        Wait N milliseconds
                       (the scripted options run in the order given, each when the program is ready)
  --no-tray            Show no tray icon (closing the window then always quits)
  --exit-after-ms <N>  Close the window by itself after N milliseconds
  --stats              Print start-up and paint timings when the window closes
  -h, --help           Show this text
  -V, --version        Show the version

Press F1 inside the program for the keys.";

/// What was asked for on the command line.
#[derive(Debug, Default, PartialEq)]
pub struct Args {
    pub demo: bool,
    pub data_dir: Option<PathBuf>,
    pub core_lib: Option<PathBuf>,
    /// `Some(true)` is dark.
    pub dark: Option<bool>,
    pub style: Option<sx_presentation::UiStyle>,
    pub keys: Option<sx_presentation::KeyMode>,
    pub size: Option<(u32, u32)>,
    pub scale: Option<f32>,
    pub render: Option<PathBuf>,
    pub bench: bool,
    pub steps: Vec<Step>,
    pub exit_after: Option<Duration>,
    pub stats: bool,
    pub no_tray: bool,
    pub help: bool,
    pub version: bool,
}

fn size(text: &str) -> Result<(u32, u32), String> {
    let parsed = text.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    parsed.filter(|(w, h)| *w >= 200 && *h >= 200).ok_or_else(|| format!("--size takes WIDTHxHEIGHT (at least 200x200), not {text}"))
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut unlock = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name.to_owned(), Some(value.to_owned())),
            _ => (arg.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| args.next()).ok_or_else(|| format!("{name} needs a value"));
        match name.as_str() {
            "--demo" => parsed.demo = true,
            "--data-dir" => parsed.data_dir = Some(value()?.into()),
            "--core-lib" => parsed.core_lib = Some(value()?.into()),
            "--theme" => {
                parsed.dark = Some(match value()?.as_str() {
                    "dark" => true,
                    "light" => false,
                    other => return Err(format!("--theme takes light or dark, not {other}")),
                });
            }
            "--style" => {
                let word = value()?;
                parsed.style = Some(sx_presentation::UiStyle::from_word(&word).ok_or_else(|| format!("--style takes normal, minimal or bubbles, not {word}"))?);
            }
            "--keys" => {
                let word = value()?;
                parsed.keys = Some(sx_presentation::KeyMode::from_word(&word).ok_or_else(|| format!("--keys takes standard or vim, not {word}"))?);
            }
            "--size" => parsed.size = Some(size(&value()?)?),
            "--scale" => {
                let factor: f32 = value()?.parse().map_err(|_| "--scale takes a number".to_owned())?;
                if !(0.5..=4.0).contains(&factor) {
                    return Err("--scale takes a factor from 0.5 to 4".to_owned());
                }
                parsed.scale = Some(factor);
            }
            "--render" => parsed.render = Some(value()?.into()),
            "--bench" => parsed.bench = true,
            "--passphrase-demo" => unlock = true,
            "--open-chat" => parsed.steps.push(Step::OpenChat(value()?)),
            "--type" => parsed.steps.push(Step::Type(value()?)),
            "--send" => parsed.steps.push(Step::Send),
            "--attach" => {
                // The file browser takes whole paths only.
                let path = PathBuf::from(value()?);
                let whole = std::path::absolute(&path).unwrap_or(path);
                parsed.steps.push(Step::Attach(whole.to_string_lossy().into_owned()));
            }
            "--profile" => parsed.steps.push(Step::Profile(value()?)),
            "--invite" => parsed.steps.push(Step::Invite(value()?.into())),
            "--connect" => parsed.steps.push(Step::Connect(value()?)),
            "--wait-text" => parsed.steps.push(Step::WaitText(value()?)),
            "--save-files" => {
                let path = PathBuf::from(value()?);
                parsed.steps.push(Step::SaveFiles(std::path::absolute(&path).unwrap_or(path)));
            }
            "--wait-ms" => {
                let ms = value()?.parse().map_err(|_| "--wait-ms takes a number of milliseconds".to_owned())?;
                parsed.steps.push(Step::Wait(ms));
            }
            "--show" => {
                let what = value()?;
                if what != "unlock" && !SHOWABLE.contains(&what.as_str()) {
                    return Err(format!("--show does not know {what}; it knows: unlock, {}", SHOWABLE.join(", ")));
                }
                parsed.steps.push(Step::Show(what));
            }
            "--exit-after-ms" => {
                let ms: u64 = value()?.parse().map_err(|_| "--exit-after-ms takes a number of milliseconds".to_owned())?;
                parsed.exit_after = Some(Duration::from_millis(ms));
            }
            "--stats" => parsed.stats = true,
            "--no-tray" => parsed.no_tray = true,
            "-h" | "--help" => parsed.help = true,
            "-V" | "--version" => parsed.version = true,
            other => return Err(format!("unknown option: {other}")),
        }
    }
    if (parsed.render.is_some() || parsed.bench) && !parsed.demo {
        return Err("--render and --bench draw the demo data: add --demo".to_owned());
    }
    // `--show unlock` stops at the unlock screen; any other step of a demo needs it passed.
    let stay_locked = parsed.steps.contains(&Step::Show("unlock".to_owned()));
    parsed.steps.retain(|step| *step != Step::Show("unlock".to_owned()));
    let scripted = !parsed.steps.is_empty() || parsed.render.is_some() || parsed.bench || unlock;
    if parsed.demo && scripted && !stay_locked {
        parsed.steps.insert(0, Step::Unlock("demo".to_owned()));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        parse(list.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn options_are_parsed_in_both_spellings() {
        let parsed = args(&["--demo", "--data-dir", "/tmp/d", "--core-lib=/opt/lib.so", "--theme", "dark", "--size=800x600"]).unwrap();
        assert!(parsed.demo && !parsed.help);
        assert_eq!(parsed.data_dir, Some("/tmp/d".into()));
        assert_eq!(parsed.core_lib, Some("/opt/lib.so".into()));
        assert_eq!((parsed.dark, parsed.size), (Some(true), Some((800, 600))));
        assert!(args(&["--data-dir"]).unwrap_err().contains("needs a value"));
        assert!(args(&["--frobnicate"]).unwrap_err().contains("unknown option"));
        assert!(args(&["--theme", "pink"]).is_err() && args(&["--size", "big"]).is_err());
        assert!(args(&["-h"]).unwrap().help && args(&["-V"]).unwrap().version);
        assert!(args(&["--no-tray"]).unwrap().no_tray && !args(&[]).unwrap().no_tray);
    }

    #[test]
    fn scripted_demo_runs_unlock_by_themselves() {
        let parsed = args(&["--demo", "--open-chat", "Bob", "--show", "chat-info"]).unwrap();
        assert_eq!(
            parsed.steps,
            [Step::Unlock("demo".into()), Step::OpenChat("Bob".into()), Step::Show("chat-info".into())]
        );
        assert!(args(&["--demo"]).unwrap().steps.is_empty(), "a plain demo asks for the passphrase");
        assert!(args(&["--demo", "--render", "a.png", "--show", "unlock"]).unwrap().steps.is_empty());
        assert!(args(&["--render", "a.png"]).unwrap_err().contains("--demo"));
        assert!(args(&["--show", "nonsense"]).is_err());
    }
}
