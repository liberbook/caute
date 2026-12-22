//! The little arithmetic on the core's timestamps that the gateway needs.

/// The moment one second before `timestamp` (RFC 3339, UTC, as the core
/// writes them), to the second. `None` when the text is not such a timestamp.
pub fn second_before(timestamp: &str) -> Option<String> {
    let number = |range: std::ops::Range<usize>| timestamp.get(range)?.parse::<i64>().ok();
    let bytes = timestamp.as_bytes();
    if bytes.len() < 20 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second - 1;
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    Some(format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3_600, rest % 3_600 / 60, rest % 60))
}

/// Days since 1970-01-01 of a date in the Gregorian calendar
/// (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_second_earlier_whatever_the_precision() {
        assert_eq!(second_before("2026-12-21T13:48:29.395443154Z").as_deref(), Some("2026-12-21T13:48:28Z"));
        assert_eq!(second_before("2026-12-21T13:25:49Z").as_deref(), Some("2026-12-21T13:25:48Z"));
    }

    #[test]
    fn borrows_across_minutes_days_months_and_years() {
        assert_eq!(second_before("2026-12-21T13:00:00Z").as_deref(), Some("2026-12-21T12:59:59Z"));
        assert_eq!(second_before("2026-12-21T00:00:00.5Z").as_deref(), Some("2026-12-20T23:59:59Z"));
        assert_eq!(second_before("2026-03-01T00:00:00Z").as_deref(), Some("2026-02-28T23:59:59Z"));
        assert_eq!(second_before("2024-03-01T00:00:00Z").as_deref(), Some("2024-02-29T23:59:59Z"));
        assert_eq!(second_before("2027-01-01T00:00:00Z").as_deref(), Some("2026-12-31T23:59:59Z"));
        assert_eq!(second_before("1970-01-01T00:00:00Z").as_deref(), Some("1969-12-31T23:59:59Z"));
    }

    #[test]
    fn text_that_is_no_timestamp_gives_nothing() {
        assert_eq!(second_before(""), None);
        assert_eq!(second_before("yesterday at noon, I think"), None);
        assert_eq!(second_before("2026-13-21T13:48:29Z"), None);
        assert_eq!(second_before("2026-12-21 13:48:29Z"), None);
    }

    #[test]
    fn the_calendar_round_trips() {
        for days in [-800_000, -1, 0, 1, 59, 60, 365, 11_016, 20_808, 800_000] {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }
}

/// `YYYYMMDD_HHMMSS` (UTC) of a moment given in seconds since 1970, for the
/// names of stored pictures (`IMG_20261221_120000.jpg`, as the classic app names them).
pub fn file_stamp(unix_seconds: i64) -> String {
    let (days, rest) = (unix_seconds.div_euclid(86_400), unix_seconds.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}_{:02}{:02}{:02}", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

#[cfg(test)]
mod stamp_tests {
    #[test]
    fn file_stamps_are_calendar_dates() {
        assert_eq!(super::file_stamp(0), "19700101_000000");
        assert_eq!(super::file_stamp(1_797_854_400), "20261221_120000");
    }
}

/// A timestamp of the core in a form whose text order is the order in time.
///
/// The core writes whole seconds without a fraction (`…:05Z`, the time a
/// server stamped a message) and everything else with one (`…:05.5Z`). As
/// text the first sorts after the second, because `Z` follows `.`; with the
/// fraction always written, nine digits long, text order is time order.
pub fn sortable(timestamp: &str) -> String {
    let Some(body) = timestamp.strip_suffix('Z') else {
        return timestamp.to_owned();
    };
    let (seconds, fraction) = body.split_once('.').unwrap_or((body, ""));
    if !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return timestamp.to_owned();
    }
    let digits: String = fraction.chars().chain(std::iter::repeat('0')).take(9).collect();
    format!("{seconds}.{digits}Z")
}

#[cfg(test)]
mod sortable_tests {
    use super::sortable;

    #[test]
    fn whole_seconds_sort_before_their_fractions() {
        let (server, local) = ("2026-12-21T15:55:05Z", "2026-12-21T15:55:05.5Z");
        // As the core writes them the order is wrong...
        assert!(server > local);
        // ...and right once both carry the fraction.
        assert!(sortable(server) < sortable(local));
        assert_eq!(sortable(server), "2026-12-21T15:55:05.000000000Z");
        assert_eq!(sortable("2026-12-21T15:55:19.25131379Z"), "2026-12-21T15:55:19.251313790Z");
        assert_eq!(sortable("2026-12-21T15:55:19.1234567891Z"), "2026-12-21T15:55:19.123456789Z");
        assert_eq!(sortable("odd"), "odd");
        assert_eq!(sortable(""), "");
    }
}
