//! Labels: times in the user's time zone, sizes, durations.

use std::sync::Arc;

use caute_domain::Timestamp;

/// How far local time is from UTC, and since when: it changes with daylight
/// saving, and a moment is shown with the offset of its own time of year.
/// Cheap to clone. The default is UTC.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimeZone(Arc<[(i64, i32)]>);

impl TimeZone {
    /// Local time minus UTC in minutes, each from the given minute since
    /// the epoch (UTC) on, oldest first.
    pub fn new(offsets: Vec<(i64, i32)>) -> Self {
        Self(offsets.into())
    }

    /// Local time minus UTC, in minutes, at this minute since the epoch.
    pub fn offset_at(&self, minute: i64) -> i64 {
        let begun = self.0.partition_point(|(from, _)| *from <= minute);
        // Before the first one known: that one.
        self.0.get(begun.saturating_sub(1)).map_or(0, |(_, offset)| i64::from(*offset))
    }
}

/// The same offset all the year.
impl From<i32> for TimeZone {
    fn from(offset_minutes: i32) -> Self {
        Self::new(vec![(0, offset_minutes)])
    }
}

/// What time it is for the user. The front end supplies it, since the inner
/// layers have no clock and no time-zone data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockInfo {
    /// Today's local date, `YYYY-MM-DD`.
    pub today: String,
    pub zone: TimeZone,
    /// Minutes since the epoch (UTC) now, for ages and the clock of a
    /// status line; `None` where the front end gives no time (tests).
    pub now: Option<i64>,
}

impl ClockInfo {
    /// The current date from the system clock, in the given zone.
    pub fn now(zone: impl Into<TimeZone>) -> Self {
        let zone = zone.into();
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let minutes = seconds.div_euclid(60);
        let days = (minutes + zone.offset_at(minutes)).div_euclid(1440);
        let (y, m, d) = civil(days);
        Self { today: format!("{y:04}-{m:02}-{d:02}"), zone, now: Some(minutes) }
    }

    /// The local clock now, `HH:MM`; empty without a time.
    pub fn clock(&self) -> String {
        match self.now {
            Some(now) => {
                let of_day = (now + self.zone.offset_at(now)).rem_euclid(1440);
                format!("{:02}:{:02}", of_day / 60, of_day % 60)
            }
            None => String::new(),
        }
    }

    /// How long ago `at` was, short (see [`short_age`]); empty without a time.
    pub fn age(&self, at: &Timestamp) -> String {
        match (self.now, epoch_minutes(at)) {
            (Some(now), Some(then)) => short_age(now - then),
            _ => String::new(),
        }
    }
}

/// An age, short, for a column a few characters wide: `now`, `5m`, `2h`,
/// `1d`, `5w`, `3mo`, `2y`. Negative ages (clocks apart) are `now`.
pub fn short_age(minutes: i64) -> String {
    const DAY: i64 = 1440;
    match minutes {
        m if m < 1 => "now".to_owned(),
        m if m < 60 => format!("{m}m"),
        m if m < DAY => format!("{}h", m / 60),
        m if m < 7 * DAY => format!("{}d", m / DAY),
        m if m < 60 * DAY => format!("{}w", m / (7 * DAY)),
        m if m < 365 * DAY => format!("{}mo", m / (30 * DAY)),
        m => format!("{}y", m / (365 * DAY)),
    }
}

/// How long a chat was quiet before a day rule, when it is worth saying:
/// `20h idle` for a gap of [`IDLE_AFTER_HOURS`] hours or more, `3d idle`
/// from two days on. `None` for a shorter gap.
pub fn idle_label(minutes: i64) -> Option<String> {
    let hours = minutes / 60;
    match hours {
        h if h < IDLE_AFTER_HOURS => None,
        h if h < 48 => Some(format!("{h}h idle")),
        h => Some(format!("{}d idle", h / 24)),
    }
}

/// A day rule names the silence before it from this many hours on.
pub const IDLE_AFTER_HOURS: i64 = 4;

/// A file size in a few characters, as `ls -h` writes it: `512B`, `196K`,
/// `2.3M`, `188M`, `1.1G`.
pub fn short_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["K", "M", "G", "T"];
    if bytes < 1024 {
        return format!("{bytes}B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1}{}", UNITS[unit])
    } else {
        format!("{value:.0}{}", UNITS[unit])
    }
}

/// The date of a day rule in the terminal manner: `Tue 22 Dec`, with the
/// year when it is not this one (`Tue 22 Dec 2025`).
pub fn short_day(date: &str, clock: &ClockInfo) -> String {
    const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    let Some(day) = date_days(date) else {
        return date.to_owned();
    };
    let (y, m, d) = civil(day);
    let weekday = WEEKDAYS[day.rem_euclid(7) as usize];
    let same_year = clock.today.get(..4) == date.get(..4);
    if same_year {
        format!("{weekday} {d} {}", MONTHS[(m - 1) as usize])
    } else {
        format!("{weekday} {d} {} {y}", MONTHS[(m - 1) as usize])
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
    let utc = days * 1440 + hour * 60 + minute;
    let minutes = utc + clock.zone.offset_at(utc);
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

    #[test]
    fn short_ages_sizes_idle_times_and_days() {
        let ages: Vec<String> = [0, -3, 5, 59, 120, 1440, 6 * 1440, 35 * 1440, 95 * 1440, 800 * 1440].into_iter().map(short_age).collect();
        assert_eq!(ages, ["now", "now", "5m", "59m", "2h", "1d", "6d", "5w", "3mo", "2y"]);
        assert_eq!(short_age(61 * 1440), "2mo");
        assert_eq!(idle_label(3 * 60), None);
        assert_eq!(idle_label(20 * 60 + 9).as_deref(), Some("20h idle"));
        assert_eq!(idle_label(80 * 60).as_deref(), Some("3d idle"));
        assert_eq!(short_size(500), "500B");
        assert_eq!(short_size(196 * 1024), "196K");
        assert_eq!(short_size(2_400_000), "2.3M");
        assert_eq!(short_size(188 * 1024 * 1024 + 7), "188M");
        let c = clock("2026-12-22", 0);
        assert_eq!(short_day("2026-12-22", &c), "Tue 22 Dec");
        assert_eq!(short_day("2025-12-22", &c), "Mon 22 Dec 2025");
        let now = ClockInfo { now: Some(epoch_minutes(&Timestamp("2026-12-22T14:52:00Z".into())).unwrap()), ..clock("2026-12-22", 60) };
        assert_eq!(now.clock(), "15:52");
        assert_eq!(now.age(&Timestamp("2026-12-21T14:52:00Z".into())), "1d");
    }

    fn clock(today: &str, offset_minutes: i32) -> ClockInfo {
        ClockInfo { today: today.into(), zone: offset_minutes.into(), now: None }
    }

    // review format.rs:159
    #[test]
    fn a_moment_is_shown_with_the_offset_of_its_own_time_of_year() {
        let minute = |text: &str| epoch_minutes(&Timestamp(text.into())).unwrap();
        // Rome in 2026.
        let zone = TimeZone::new(vec![
            (minute("2025-10-26T01:00:00Z"), 60),
            (minute("2026-03-29T01:00:00Z"), 120),
            (minute("2026-10-25T01:00:00Z"), 60),
        ]);
        let winter = ClockInfo { today: "2026-12-26".into(), zone, now: Some(minute("2026-12-26T08:00:00Z")) };
        let shown = |text: &str| local(&Timestamp(text.into()), &winter);
        assert_eq!(shown("2026-07-10T10:00:00Z").clock, "12:00");
        assert_eq!(shown("2026-12-10T10:00:00Z").clock, "11:00");
        assert_eq!(shown("2026-07-10T22:30:00Z"), LocalTime { date: "2026-07-11".into(), clock: "00:30".into() });
        assert_eq!((shown("2026-03-29T00:59:00Z").clock, shown("2026-03-29T01:00:00Z").clock), ("01:59".into(), "03:00".into()));
        assert_eq!(shown("2020-01-01T10:00:00Z").clock, "11:00", "before the first one known");
        // A program left running over the change.
        assert_eq!(winter.clock(), "09:00");
        assert_eq!(ClockInfo { now: Some(minute("2026-07-01T08:00:00Z")), ..winter }.clock(), "10:00");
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
