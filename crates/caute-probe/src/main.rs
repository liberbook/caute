//! Loads the chat core on a scratch data folder, runs the start-up commands
//! and reports how long each step took and how much memory the process holds.
//!
//! It refuses to touch a folder that already holds a database unless told so,
//! so it cannot be pointed at real data by accident.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use caute_ffi::{Core, RtsOptions, Runtime};

const DEFAULT_CORE: &str = "/opt/simplex/lib/app/resources/libsimplex.so";

const USAGE: &str = "\
caute-probe --data-dir DIR [options]

  --data-dir DIR     scratch folder for the database (created; must be empty)
  --core-lib FILE    libsimplex.so to load (default: $SIMPLEX_LIB, then the installed app)
  --alloc MB         runtime allocation area, -A (default 64)
  --heap MB          runtime heap hint, -H; 0 for none (default 64)
  --moving-gc        do not use the non-moving collector
  --start            also start the chat (connects to the SimpleX servers)
  --settle SECONDS   wait this long after the last step before the final reading (default 2)
  --fixtures DIR     save every response and event as JSON files in DIR
  --reuse            allow a data folder that already holds a database
";

#[derive(Debug)]
struct Options {
    data_dir: PathBuf,
    core_lib: PathBuf,
    rts: RtsOptions,
    start: bool,
    settle: Duration,
    fixtures: Option<PathBuf>,
    reuse: bool,
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("caute-probe: {message}");
            ExitCode::FAILURE
        }
    }
}

fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut data_dir = None;
    let mut core_lib = std::env::var_os("SIMPLEX_LIB").map(PathBuf::from);
    let mut rts = RtsOptions::CLASSIC;
    let mut start = false;
    let mut settle = Duration::from_secs(2);
    let mut fixtures = None;
    let mut reuse = false;
    while let Some(argument) = arguments.next() {
        let mut value = |name: &str| arguments.next().ok_or(format!("{name} needs a value"));
        match argument.as_str() {
            "--data-dir" => data_dir = Some(PathBuf::from(value("--data-dir")?)),
            "--core-lib" => core_lib = Some(PathBuf::from(value("--core-lib")?)),
            "--alloc" => rts.allocation_area_mb = number(&value("--alloc")?)?,
            "--heap" => rts.heap_mb = number(&value("--heap")?)?,
            "--moving-gc" => rts.nonmoving_gc = false,
            "--start" => start = true,
            "--settle" => settle = Duration::from_secs(number(&value("--settle")?)?.into()),
            "--fixtures" => fixtures = Some(PathBuf::from(value("--fixtures")?)),
            "--reuse" => reuse = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(Options {
        data_dir: data_dir.ok_or("--data-dir is required")?,
        core_lib: core_lib.unwrap_or_else(|| PathBuf::from(DEFAULT_CORE)),
        rts,
        start,
        settle,
        fixtures,
        reuse,
    })
}

fn number(text: &str) -> Result<u32, String> {
    text.parse().map_err(|_| format!("`{text}` is not a number"))
}

fn run(options: &Options) -> Result<(), String> {
    prepare_data_dir(options)?;
    if let Some(fixtures) = &options.fixtures {
        fs::create_dir_all(fixtures).map_err(|e| format!("{}: {e}", fixtures.display()))?;
    }
    let mut report = Report::new(options.fixtures.clone());
    report.line("process started");

    let runtime = Runtime::load(&options.core_lib, &options.rts).map_err(|e| e.to_string())?;
    report.line("core loaded, Haskell runtime started");

    let prefix = options.data_dir.join("simplex_v1");
    let opened = runtime.open(&prefix, "", "yesUp").map_err(|e| e.to_string())?;
    report.save("migrate_init", &opened.report);
    report.line("database created and migrated");
    let core = opened.core.ok_or_else(|| format!("the database did not open: {}", opened.report))?;

    let paths = format!(
        "/set file paths {{\"appFilesFolder\":{},\"appTempFolder\":{},\"appAssetsFolder\":{},\"appRemoteHostsFolder\":{}}}",
        json_path(&options.data_dir.join("simplex_v1_files")),
        json_path(&options.data_dir.join("tmp")),
        json_path(&options.data_dir.join("simplex_v1_assets")),
        json_path(&options.data_dir.join("remote_hosts")),
    );
    let user = "/_create user {\"profile\":{\"displayName\":\"probe\",\"fullName\":\"\"},\"pastTimestamp\":false}";
    let mut commands = vec![
        ("version", "/version"),
        ("set_file_paths", paths.as_str()),
        ("files_encrypt", "/_files_encrypt on"),
        ("active_user_none", "/u"),
        ("create_user", user),
        ("active_user", "/u"),
        ("users", "/users"),
        ("operators", "/_operators"),
        ("network", "/network"),
        ("check_running", "/_check running"),
        ("show_address", "/_show_address 1"),
        ("ttl", "/_ttl 1"),
        ("get_chats", "/_get chats 1 pcc=on"),
        ("get_tags", "/_get tags 1"),
    ];
    if options.start {
        commands.push(("start", "/_start main=on"));
        commands.push(("create_note_item", "/_create *1 json [{\"msgContent\":{\"type\":\"text\",\"text\":\"hello *bold* https://simplex.chat\"}}]"));
        commands.push(("get_chat_notes", "/_get chat *1 count=10"));
        commands.push(("invitation", "/_connect 1 incognito=off"));
        commands.push(("get_chats_after", "/_get chats 1 pcc=on"));
    }
    for (name, command) in commands {
        send(&core, &mut report, name, command)?;
    }

    let markdown = runtime.parse_markdown("hello *bold* _italic_ `code` @alice #secret#").map_err(|e| e.to_string())?;
    report.save("parse_markdown", &markdown);

    let deadline = Instant::now() + options.settle;
    let mut events = 0;
    while Instant::now() < deadline {
        if let Some(event) = core.receive(200_000).map_err(|e| e.to_string())? {
            events += 1;
            report.save(&format!("event_{events:02}"), &event);
        }
    }
    report.line(&format!("settled, {events} event(s) received"));

    if options.start {
        send(&core, &mut report, "stop", "/_stop")?;
    }
    core.close_store().map_err(|e| e.to_string())?;
    report.line("store closed");
    Ok(())
}

fn prepare_data_dir(options: &Options) -> Result<(), String> {
    let dir = &options.data_dir;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let holds_database = dir.join("simplex_v1_chat.db").exists() || dir.join("simplex_v1_agent.db").exists();
    if holds_database && !options.reuse {
        return Err(format!(
            "{} already holds a database; the probe works on scratch folders only (--reuse to override)",
            dir.display()
        ));
    }
    for sub in ["simplex_v1_files", "tmp", "simplex_v1_assets", "remote_hosts"] {
        fs::create_dir_all(dir.join(sub)).map_err(|e| format!("{}: {e}", dir.join(sub).display()))?;
    }
    Ok(())
}

fn send(core: &Core, report: &mut Report, name: &str, command: &str) -> Result<(), String> {
    let response = core.send(command).map_err(|e| e.to_string())?;
    report.save(name, &response);
    let outcome = if response.starts_with("{\"error\"") { "ERROR" } else { "ok" };
    let shown: String = command.chars().take(48).collect();
    report.line(&format!("{shown}  [{outcome}, {} bytes]", response.len()));
    Ok(())
}

fn json_path(path: &Path) -> String {
    let mut out = String::from("\"");
    for c in path.to_string_lossy().chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Prints one line per step: time since start, time of the step, memory held.
#[derive(Debug)]
struct Report {
    started: Instant,
    last: Instant,
    fixtures: Option<PathBuf>,
}

impl Report {
    fn new(fixtures: Option<PathBuf>) -> Self {
        let now = Instant::now();
        println!("{:>9} {:>9} {:>9} {:>9}  step", "total ms", "step ms", "RSS MB", "peak MB");
        Self { started: now, last: now, fixtures }
    }

    fn line(&mut self, step: &str) {
        let now = Instant::now();
        let (rss, peak) = memory_mb();
        println!(
            "{:>9.1} {:>9.1} {:>9.1} {:>9.1}  {step}",
            millis(now - self.started),
            millis(now - self.last),
            rss,
            peak
        );
        self.last = now;
    }

    fn save(&self, name: &str, json: &str) {
        if let Some(dir) = &self.fixtures {
            let file = dir.join(format!("{name}.json"));
            if let Err(error) = fs::write(&file, json) {
                eprintln!("caute-probe: {}: {error}", file.display());
            }
        }
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Resident and peak resident memory of this process, in megabytes.
fn memory_mb() -> (f64, f64) {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|kb| kb.parse::<f64>().ok())
            .map_or(0.0, |kb| kb / 1024.0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}
