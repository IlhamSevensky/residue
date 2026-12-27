//! RFC 3339 timestamps without an extra crate.

use std::time::{SystemTime, UNIX_EPOCH};

/// Nanoseconds since 1970, for a name that isn't taken yet. Not a secret.
pub fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// `2026-12-26T08:00:00Z` for the given time.
pub fn rfc3339(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Seconds since 1970 of an RFC 3339 time.
pub fn seconds(t: &str) -> Option<i64> {
    let n = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let days = days_from_civil(n(0, 4)?, n(5, 7)?, n(8, 10)?);
    Some(days * 86_400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

/// Seconds from an RFC 3339 time to `now`; negative for a time in the future.
pub fn seconds_between(then: &str, now: SystemTime) -> Option<i64> {
    let secs = seconds(then)?;
    let now = now.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(now - secs)
}

/// When a PC was last started, by its clock, and for how many seconds it had been
/// running when that was written down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boot<'a> {
    pub at: &'a str,
    /// Missing in records of older versions.
    pub up: Option<u64>,
}

/// Whether the PC has started again between `then` and `now`. The clock can be set in
/// between, so a shorter uptime counts first: that never happens without a restart. A
/// start that seems to be earlier than before is a clock that was set back.
pub fn restarted(then: Boot, now: Boot) -> bool {
    if let (Some(a), Some(b)) = (then.up, now.up) {
        if b < a {
            return true;
        }
    }
    match (seconds(then.at), seconds(now.at)) {
        (Some(a), Some(b)) => b - a > 180,
        _ => true,
    }
}

/// Whole days from an RFC 3339 time to `now`; 0 for a time in the future.
pub fn days_since(then: &str, now: SystemTime) -> Option<u32> {
    let secs = seconds(then)?;
    let now = now.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(((now - secs).max(0) / 86_400) as u32)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// `20261226-080000` for file names.
pub fn file_stamp(t: SystemTime) -> String {
    rfc3339(t)
        .replace(['-', ':'], "")
        .replace('T', "-")
        .trim_end_matches('Z')
        .to_string()
}

// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_restart_is_told_from_a_clock_that_was_set() {
        let b = |at, up| Boot { at, up };
        let then = b("2026-12-26T08:00:00Z", Some(7200));
        // Counted a little differently, and still the same start.
        assert!(!restarted(then, b("2026-12-26T08:00:20Z", Some(9000))));
        // Restarted, also when the clock was set back at the same time.
        assert!(restarted(then, b("2026-12-26T10:30:00Z", Some(60))));
        assert!(restarted(then, b("2026-12-26T08:00:00Z", Some(60))));
        assert!(restarted(then, b("2026-12-27T08:00:00Z", Some(90_000))));
        // Only the clock was set back.
        assert!(!restarted(then, b("2026-12-26T05:00:00Z", Some(9000))));
        // A record without the uptime.
        assert!(!restarted(b(then.at, None), b(then.at, Some(1))));
        assert!(restarted(b("?", None), then));
    }

    #[test]
    fn formats() {
        let t = UNIX_EPOCH + Duration::from_secs(1_798_272_000); // 2026-12-26T08:00:00Z
        assert_eq!(rfc3339(t), "2026-12-26T08:00:00Z");
        assert_eq!(file_stamp(t), "20261226-080000");
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn days_back() {
        let now = UNIX_EPOCH + Duration::from_secs(1_798_272_000);
        for d in [0u64, 1, 59, 60, 365, 800, 9000] {
            let then = rfc3339(now - Duration::from_secs(d * 86_400));
            assert_eq!(days_since(&then, now), Some(d as u32), "{then}");
        }
        assert_eq!(days_since("2026-12-25T08:00:01Z", now), Some(0));
        assert_eq!(days_since("2027-01-01T00:00:00Z", now), Some(0));
        assert_eq!(days_since("yesterday", now), None);
    }
}
