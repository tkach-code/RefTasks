//! The one clock: now, today and the dates and times shown to members, all in the
//! server's time zone (`TZ`, or UTC without it). Stored times are UTC
//! `YYYY-MM-DDTHH:MM:SSZ`, as SQLite's `strftime` writes them.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

use crate::shared::task::format_day;

/// Now, in the server's time zone.
pub fn now() -> ZonedDateTime {
    ZonedDateTime::now()
}

/// The date `at` falls on in its zone, as `YYYY-MM-DD`: what Overdue is measured against.
pub fn day(at: &ZonedDateTime) -> String {
    at.strftime("%Y-%m-%d").to_string()
}

/// Today in the server's time zone, as `YYYY-MM-DD`.
pub fn today() -> String {
    day(&now())
}

/// `at` as a stored UTC timestamp, `YYYY-MM-DDTHH:MM:SSZ`.
pub fn stamp(at: &ZonedDateTime) -> String {
    in_zone(at.timestamp(), &TimeZone::UTC)
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn in_zone(at: Timestamp, zone: &TimeZone) -> ZonedDateTime {
    at.to_zoned_datetime(zone.clone())
}

/// A stored UTC timestamp as `YYYY-MM-DD HH:MM` in `zone`, or as stored if it is odd.
pub fn local_time(utc: &str, zone: &TimeZone) -> String {
    match utc.parse::<Timestamp>() {
        Ok(at) => in_zone(at, zone).strftime("%Y-%m-%d %H:%M").to_string(),
        Err(_) => utc.to_string(),
    }
}

/// When a file was made, as a name prefix `YYYYMMDD-HHMMSS-` in `at`'s zone.
pub fn file_prefix(at: &ZonedDateTime) -> String {
    format!("{}-", at.strftime("%Y%m%d-%H%M%S"))
}

/// How long before `now` a stored UTC time was: "just now", "5 min ago", "3 h ago",
/// "2 d ago", then the day itself ("8 Jul 2025", in `now`'s zone) after a week.
pub fn ago(stored: &str, now: &ZonedDateTime) -> String {
    let Ok(then) = stored.parse::<Timestamp>() else {
        return stored.get(..10).map(format_day).unwrap_or_default();
    };
    let secs = (now.timestamp().as_second() - then.as_second()).max(0);
    match secs {
        0..60 => "just now".to_string(),
        60..3_600 => format!("{} min ago", secs / 60),
        3_600..86_400 => format!("{} h ago", secs / 3_600),
        86_400..604_800 => format!("{} d ago", secs / 86_400),
        _ => format_day(&day(&in_zone(then, now.time_zone()))),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A fixed "now" for tests: 2030-01-01 00:00 UTC.
    pub fn at_2030() -> ZonedDateTime {
        "2030-01-01T00:00:00[UTC]".parse().unwrap()
    }

    fn kyiv(local: &str) -> ZonedDateTime {
        format!("{local}[Europe/Kyiv]").parse().unwrap()
    }

    #[test]
    fn today_is_the_date_in_the_zone() {
        // 23:30 UTC on 5 December is already 6 December in Kyiv (UTC+2).
        let late = kyiv("2026-12-06T01:30:00");
        assert_eq!(stamp(&late), "2026-12-05T23:30:00Z");
        assert_eq!(day(&late), "2026-12-06");
        assert_eq!(day(&kyiv("2026-12-05T23:59:59")), "2026-12-05");
    }

    #[test]
    fn ago_counts_from_now() {
        let now = at_2030();
        assert_eq!(ago("2029-12-31T23:59:30Z", &now), "just now");
        assert_eq!(ago("2029-12-31T23:55:00Z", &now), "5 min ago");
        assert_eq!(ago("2029-12-31T21:00:00Z", &now), "3 h ago");
        assert_eq!(ago("2029-12-30T00:00:00Z", &now), "2 d ago");
        assert_eq!(ago("2030-01-01T00:00:10Z", &now), "just now", "clock skew");
        assert_eq!(ago("2025-07-08T12:00:00Z", &now), "8 Jul 2025");
        assert_eq!(ago("2025-07-08 odd", &now), "8 Jul 2025");
    }

    #[test]
    fn an_old_time_shows_its_day_in_the_zone() {
        // 22:30 UTC on 8 July is 9 July in Kyiv (UTC+3 in summer).
        assert_eq!(
            ago("2025-07-08T22:30:00Z", &kyiv("2030-01-01T00:00:00")),
            "9 Jul 2025"
        );
        assert_eq!(ago("2025-07-08T22:30:00Z", &at_2030()), "8 Jul 2025");
    }

    #[test]
    fn stored_times_show_in_the_zone() {
        let zone = kyiv("2026-12-05T00:00:00").time_zone().clone();
        assert_eq!(
            local_time("2026-12-05T07:07:03Z", &zone),
            "2026-12-05 09:07"
        );
        assert_eq!(local_time("odd", &zone), "odd");
        assert_eq!(
            file_prefix(&kyiv("2026-12-05T09:07:03")),
            "20261205-090703-"
        );
    }
}
