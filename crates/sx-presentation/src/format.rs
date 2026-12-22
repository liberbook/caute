//! Labels: times in the user's time zone, sizes, durations.

use sx_domain::Timestamp;

/// What time it is for the user. The front end supplies it, since the inner
/// layers have no clock and no time-zone data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockInfo {
    /// Today's local date, `YYYY-MM-DD`.
    pub today: String,
    /// Local time minus UTC, in minutes.
    pub offset_minutes: i32,
}

impl ClockInfo {
    /// The current date from the system clock, for the given offset.
    pub fn now(offset_minutes: i32) -> Self {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let days = (seconds + i64::from(offset_minutes) * 60).div_euclid(86_400);
        let (y, m, d) = civil(days);
        Self { today: format!("{y:04}-{m:02}-{d:02}"), offset_minutes }
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Days since 1970-01-01 to year, month, day (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub(crate) fn date_days(date: &str) -> Option<i64> {
    let part = |range: std::ops::Range<usize>| date.get(range)?.parse::<i64>().ok();
    Some(days_from_civil(part(0..4)?, part(5..7)?, part(8..10)?))
}

/// A moment in the user's time zone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalTime {
    /// `YYYY-MM-DD`
    pub date: String,
    /// `HH:MM`
    pub clock: String,
}

/// Converts a timestamp of the core (RFC 3339, UTC) to local date and time.
/// Text that is not a timestamp gives empty labels rather than an error.
pub fn local(at: &Timestamp, clock: &ClockInfo) -> LocalTime {
    let text = at.0.as_str();
    let part = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (Some(days), Some(hour), Some(minute)) = (date_days(text), part(11..13), part(14..16)) else {
        return LocalTime::default();
    };
    let minutes = days * 1440 + hour * 60 + minute + i64::from(clock.offset_minutes);
    let (y, m, d) = civil(minutes.div_euclid(1440));
    let of_day = minutes.rem_euclid(1440);
    LocalTime { date: format!("{y:04}-{m:02}-{d:02}"), clock: format!("{:02}:{:02}", of_day / 60, of_day % 60) }
}

/// Minutes since the epoch of a core timestamp, for comparing how far
/// apart two messages are; `None` when the text is not a timestamp.
pub fn epoch_minutes(at: &Timestamp) -> Option<i64> {
    let text = at.0.as_str();
    let part = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    Some(date_days(text)? * 1440 + part(11..13)? * 60 + part(14..16)?)
}

/// A moment as date and time in the user's time zone: `21 Dec 2026, 13:25`.
/// `None` when the text is not a timestamp of the core.
pub fn date_time(at: &Timestamp, clock: &ClockInfo) -> Option<String> {
    let text = at.0.as_str();
    // `2026-12-21T13:25:49.487Z`: anything else is some other kind of fact.
    let shaped = text.len() >= 20 && text.as_bytes().get(10) == Some(&b'T') && (text.ends_with('Z') || text.contains('+'));
    if !shaped {
        return None;
    }
    let time = local(at, clock);
    let day = date_days(&time.date)?;
    let (y, m, d) = civil(day);
    Some(format!("{d} {} {y}, {}", MONTHS[(m - 1) as usize], time.clock))
}

/// A date for a separator between messages: `Today`, `Yesterday`, `21 Dec 2026`.
pub fn day_label(date: &str, clock: &ClockInfo) -> String {
    let (Some(day), Some(today)) = (date_days(date), date_days(&clock.today)) else {
        return date.to_owned();
    };
    match today - day {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => {
            let (y, m, d) = civil(day);
            format!("{d} {} {y}", MONTHS[(m - 1) as usize])
        }
    }
}

/// The time of a chat's last activity, short: the clock today, else the day.
pub fn list_time(at: &Timestamp, clock: &ClockInfo) -> String {
    let time = local(at, clock);
    let (Some(day), Some(today)) = (date_days(&time.date), date_days(&clock.today)) else {
        return String::new();
    };
    match today - day {
        0 => time.clock,
        1 => "Yesterday".to_owned(),
        _ => {
            let (y, m, d) = civil(day);
            let same_year = clock.today.get(..4) == time.date.get(..4);
            if same_year {
                format!("{d} {}", MONTHS[(m - 1) as usize])
            } else {
                format!("{d} {} {y}", MONTHS[(m - 1) as usize])
            }
        }
    }
}

/// A file size as people read it.
pub fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// A time span, short: `30s`, `5min`, `1h`, `1d`, `1w`, `1mo`.
pub fn duration_label(seconds: u32) -> String {
    match seconds {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}min", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s if s < 7 * 86_400 => format!("{}d", s / 86_400),
        s if s < 30 * 86_400 => format!("{}w", s / (7 * 86_400)),
        s => format!("{}mo", s / (30 * 86_400)),
    }
}

/// The length of a recording: `0:14`.
pub fn length_label(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(today: &str, offset_minutes: i32) -> ClockInfo {
        ClockInfo { today: today.into(), offset_minutes }
    }

    #[test]
    fn local_time_crosses_midnight_and_years() {
        let at = Timestamp("2026-12-31T23:30:15.123Z".into());
        assert_eq!(local(&at, &clock("", 0)), LocalTime { date: "2026-12-31".into(), clock: "23:30".into() });
        assert_eq!(local(&at, &clock("", 60)), LocalTime { date: "2027-01-01".into(), clock: "00:30".into() });
        let early = Timestamp("2024-03-01T00:10:00Z".into());
        assert_eq!(local(&early, &clock("", -330)).date, "2024-02-29");
        assert_eq!(local(&Timestamp("soon".into()), &clock("", 0)), LocalTime::default());
    }

    #[test]
    fn days_are_named_relative_to_today() {
        let now = clock("2026-12-21", 0);
        assert_eq!(day_label("2026-12-21", &now), "Today");
        assert_eq!(day_label("2026-12-20", &now), "Yesterday");
        assert_eq!(day_label("2026-12-01", &now), "1 Dec 2026");
        assert_eq!(list_time(&Timestamp("2026-12-21T09:05:00Z".into()), &now), "09:05");
        assert_eq!(list_time(&Timestamp("2026-12-20T09:05:00Z".into()), &now), "Yesterday");
        assert_eq!(list_time(&Timestamp("2026-11-02T09:05:00Z".into()), &now), "2 Nov");
        assert_eq!(list_time(&Timestamp("2025-11-02T09:05:00Z".into()), &now), "2 Nov 2025");
    }

    #[test]
    fn facts_that_are_moments_are_shown_in_local_time() {
        let at = Timestamp("2026-12-21T23:40:05.123456Z".into());
        assert_eq!(date_time(&at, &clock("2026-12-21", 60)).as_deref(), Some("22 Dec 2026, 00:40"));
        assert_eq!(date_time(&Timestamp("3600 s".into()), &clock("", 0)), None);
        assert_eq!(date_time(&Timestamp("connected".into()), &clock("", 0)), None);
    }

    #[test]
    fn sizes_and_durations() {
        assert_eq!(size_label(512), "512 B");
        assert_eq!(size_label(1536), "1.5 KB");
        assert_eq!(size_label(482_133), "471 KB");
        assert_eq!(size_label(5 * 1024 * 1024 * 1024), "5.0 GB");
        let labels: Vec<_> = [30, 300, 3600, 86_400, 604_800, 2_592_000].map(duration_label).into();
        assert_eq!(labels, ["30s", "5min", "1h", "1d", "1w", "1mo"]);
        assert_eq!(length_label(74), "1:14");
    }
}
