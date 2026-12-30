//! How far local time is from UTC, and when that changes (daylight saving).
//!
//! The system's `date` is asked, which knows the time zone rules, for many
//! moments at once: a message of last summer is shown with the offset of
//! last summer. Two short calls at the start, a few milliseconds.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const WEEK: i64 = 7 * 24 * 60;
/// 2020-01-01 00:00 UTC in minutes since the epoch: no message is older.
const FIRST: i64 = 26_297_280;

/// Local time minus UTC in minutes, each from the given minute (UTC, since
/// the epoch) on, oldest first, until a year from now. Empty when it cannot
/// be found out.
pub fn utc_offsets() -> Vec<(i64, i32)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| (since.as_secs() / 60) as i64);
    changes(FIRST, now.max(FIRST) + 53 * WEEK, &|moments| ask_date(moments, None)).or_else(plain).unwrap_or_default()
}

/// The offset now, for a `date` that takes no list (not GNU).
fn plain() -> Option<Vec<(i64, i32)>> {
    let output = Command::new("date").arg("+%z").output().ok()?;
    Some(vec![(FIRST, parse_offset(String::from_utf8_lossy(&output.stdout).trim())?)])
}

/// Where the offset changes between two moments: first the weeks in which
/// it does, then the half hour in each of them.
fn changes(from: i64, to: i64, offsets_at: &dyn Fn(&[i64]) -> Option<Vec<i32>>) -> Option<Vec<(i64, i32)>> {
    let weeks: Vec<i64> = (from..=to).step_by(WEEK as usize).collect();
    let offsets = offsets_at(&weeks)?;
    let mut found = vec![(from, *offsets.first()?)];
    let changed = weeks.windows(2).zip(offsets.windows(2)).filter(|(_, offsets)| offsets[0] != offsets[1]);
    let moments: Vec<i64> = changed.flat_map(|(week, _)| (week[0]..=week[1]).step_by(30)).collect();
    if !moments.is_empty() {
        for (at, offset) in moments.iter().zip(offsets_at(&moments)?) {
            if found.last().is_some_and(|(_, last)| *last != offset) {
                found.push((*at, offset));
            }
        }
    }
    Some(found)
}

/// The offsets at these moments, in this process's time zone or in `zone`.
fn ask_date(moments: &[i64], zone: Option<&str>) -> Option<Vec<i32>> {
    let mut command = Command::new("date");
    command.args(["-f", "-", "+%z"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(zone) = zone {
        command.env("TZ", zone);
    }
    let mut child = command.spawn().ok()?;
    let mut input = child.stdin.take()?;
    let lines: String = moments.iter().map(|minute| format!("@{}\n", minute * 60)).collect();
    // Written beside the reading: neither side waits for a full pipe.
    let writer = std::thread::spawn(move || input.write_all(lines.as_bytes()));
    let output = child.wait_with_output().ok()?;
    let _ = writer.join();
    let offsets: Vec<i32> = String::from_utf8_lossy(&output.stdout).lines().map_while(parse_offset).collect();
    (offsets.len() == moments.len()).then_some(offsets)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_text_of_date_is_read() {
        assert_eq!(parse_offset("+0130"), Some(90));
        assert_eq!(parse_offset("-0500"), Some(-300));
        assert_eq!(parse_offset("UTC"), None);
    }

    // review format.rs:159
    #[test]
    fn the_changes_of_daylight_saving_are_found_to_the_hour() {
        // The rule written out, so that no time zone files are needed.
        let rome = |moments: &[i64]| ask_date(moments, Some("CET-1CEST,M3.5.0,M10.5.0/3"));
        let year_2026 = 29_453_760; // 2026-01-01 00:00 UTC
        let found = changes(year_2026, year_2026 + 53 * WEEK, &rome).expect("GNU date");
        // 29 March and 25 October 2026, 01:00 UTC.
        assert_eq!(found, [(year_2026, 60), (year_2026 + 87 * 1440 + 60, 120), (year_2026 + 297 * 1440 + 60, 60)]);
        let fixed = |moments: &[i64]| ask_date(moments, Some("IST-5:30"));
        assert_eq!(changes(year_2026, year_2026 + 53 * WEEK, &fixed).unwrap(), [(year_2026, 330)]);
    }

    #[test]
    fn this_computers_zone_is_known() {
        assert!(!utc_offsets().is_empty());
    }
}
