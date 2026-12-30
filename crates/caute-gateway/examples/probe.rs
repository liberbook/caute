//! A headless chat console for development: opens one or more scratch data
//! folders on the real chat core and runs raw commands from standard input.
//!
//! ```text
//! cargo run -p caute-gateway --example probe -- NAME=DIR [NAME=DIR ...] < script
//! ```
//!
//! Script lines: `NAME /command` sends a raw command to that core and prints
//! the raw answer; `NAME !save FILE` saves the last answer of that core;
//! `NAME !grab VAR /json/pointer` keeps a value of it as `$VAR` for later lines;
//! `!wait SECONDS` prints the raw events of every core for that long;
//! `#` starts a comment. Every folder is opened with an empty passphrase and
//! must be a scratch folder: the program refuses the classic app's folder.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use caute_application::ports::{Console, OpenOutcome, Session};
use caute_gateway::{CoreGateway, GatewayConfig, RtsOptions};

/// What is printed: without the profile every answer repeats, and cut.
fn shorten(text: &str, limit: usize) -> String {
    let compact = match serde_json::from_str::<serde_json::Value>(text) {
        Ok(mut value) => {
            if let Some(result) = value.get_mut("result").and_then(serde_json::Value::as_object_mut) {
                result.remove("user");
            }
            value.to_string()
        }
        Err(_) => text.to_owned(),
    };
    let text = compact.as_str();
    if text.len() <= limit {
        text.to_owned()
    } else {
        let cut = (0..=limit).rev().find(|index| text.is_char_boundary(*index)).unwrap_or(0);
        format!("{}… ({} bytes)", &text[..cut], text.len())
    }
}

fn main() {
    let limit: usize = std::env::var("PROBE_WIDTH").ok().and_then(|v| v.parse().ok()).unwrap_or(4000);
    let mut cores = BTreeMap::new();
    let mut last: BTreeMap<String, String> = BTreeMap::new();
    let mut variables: BTreeMap<String, String> = BTreeMap::new();
    for argument in std::env::args().skip(1) {
        let (name, folder) = argument.split_once('=').expect("arguments are NAME=DIR");
        let folder = PathBuf::from(folder);
        assert!(
            !folder.to_string_lossy().contains(".local/share/simplex"),
            "this tool is for scratch folders only"
        );
        let mut config = GatewayConfig::new(&folder);
        if let Some(core_lib) = std::env::var_os("SIMPLEX_LIB") {
            config.core_lib = core_lib.into();
        }
        config.rts = RtsOptions { allocation_area_mb: 16, heap_mb: 0, nonmoving_gc: true };
        config.encrypt_local_files = false;
        config.auto_receive_media = false;
        let gateway = CoreGateway::new(config);
        let passphrase = std::env::var("PROBE_KEY").unwrap_or_default();
        match gateway.open(&passphrase, true) {
            Ok(OpenOutcome::Opened) => {}
            other => panic!("{name}: cannot open {}: {other:?}", folder.display()),
        }
        cores.insert(name.to_owned(), gateway);
    }
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("readable input");
        let mut line = line.trim().to_owned();
        for (name, value) in &variables {
            line = line.replace(&format!("${name}"), value);
        }
        let line = line.as_str();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(seconds) = line.strip_prefix("!wait ") {
            let deadline = Instant::now() + Duration::from_secs_f64(seconds.trim().parse().expect("seconds"));
            while Instant::now() < deadline {
                for (name, gateway) in &cores {
                    while let Some(event) = gateway.receive_raw(Duration::from_millis(20)) {
                        println!("<{name}> {}", shorten(&event, limit));
                    }
                }
            }
            continue;
        }
        let (name, rest) = line.split_once(' ').expect("lines are `NAME /command`");
        let gateway = cores.get(name).unwrap_or_else(|| panic!("no core named {name}"));
        if let Some(file) = rest.strip_prefix("!save ") {
            std::fs::write(file.trim(), last.get(name).map_or("", String::as_str)).expect("writable file");
            continue;
        }
        if let Some(grab) = rest.strip_prefix("!grab ") {
            // `NAME !grab VAR /json/pointer`: keeps a value of the last answer as `$VAR`.
            let (variable, pointer) = grab.trim().split_once(' ').expect("`!grab VAR /pointer`");
            let answer: serde_json::Value = serde_json::from_str(last.get(name).map_or("null", String::as_str)).unwrap_or_default();
            let value = match answer.pointer(pointer.trim()) {
                Some(serde_json::Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
                None => panic!("{name}: nothing at {pointer} in the last answer"),
            };
            println!("${variable} = {}", shorten(&value, 200));
            variables.insert(variable.to_owned(), value);
            continue;
        }
        println!(">{name}> {rest}");
        let answer = Console::send(&**gateway, rest).unwrap_or_else(|error| format!("ERROR {error}"));
        println!("={name}= {}", shorten(&answer, limit));
        last.insert(name.to_owned(), answer);
    }
    for gateway in cores.values() {
        let _ = gateway.stop();
    }
    // `PROBE_LINGER=seconds` keeps the process alive after closing, to see
    // what the core's threads still do with a closed database.
    if let Some(seconds) = std::env::var("PROBE_LINGER").ok().and_then(|v| v.parse::<u64>().ok()) {
        std::thread::sleep(Duration::from_secs(seconds));
    }
}
