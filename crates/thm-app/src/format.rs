//! Small display formatters shared by the shell and the views.

use std::time::{SystemTime, UNIX_EPOCH};

use thm_core::rates::parse_iso8601_ms;

/// Milliseconds since the Unix epoch (negative before it).
pub fn epoch_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis() as i64,
        Err(before) => -(before.duration().as_millis() as i64),
    }
}

/// Relative age for an elapsed duration in milliseconds: `just now`,
/// `4 min ago`, `3h ago`, `2d 6h ago`, `19d ago` (artboard style).
pub fn ago_ms(elapsed_ms: i64) -> String {
    let secs = elapsed_ms.max(0) / 1000;
    let (mins, hours, days) = (secs / 60, secs / 3600, secs / 86_400);
    if mins < 1 {
        "just now".into()
    } else if hours < 1 {
        format!("{mins} min ago")
    } else if days < 1 {
        format!("{hours}h ago")
    } else if days < 7 && hours % 24 > 0 {
        format!("{days}d {}h ago", hours % 24)
    } else {
        format!("{days}d ago")
    }
}

/// Relative age of an ISO-8601 timestamp; `None` when unparseable.
pub fn ago_iso(iso: &str, now: SystemTime) -> Option<String> {
    parse_iso8601_ms(iso).map(|then| ago_ms(epoch_ms(now) - then))
}

/// Relative age of a [`SystemTime`].
pub fn ago(time: SystemTime, now: SystemTime) -> String {
    ago_ms(epoch_ms(now) - epoch_ms(time))
}

/// Cadence label: `30 s`, `5 min`, `1 h`, `90 s`.
pub fn cadence(secs: u64) -> String {
    if secs >= 3600 && secs.is_multiple_of(3600) {
        format!("{} h", secs / 3600)
    } else if secs >= 60 && secs.is_multiple_of(60) {
        format!("{} min", secs / 60)
    } else {
        format!("{secs} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ages_read_like_the_artboard() {
        assert_eq!(ago_ms(-5), "just now");
        assert_eq!(ago_ms(59_000), "just now");
        assert_eq!(ago_ms(4 * 60_000), "4 min ago");
        assert_eq!(ago_ms(3 * 3_600_000 + 5), "3h ago");
        assert_eq!(ago_ms((2 * 24 + 6) * 3_600_000), "2d 6h ago");
        assert_eq!(ago_ms(5 * 86_400_000), "5d ago");
        assert_eq!(ago_ms(19 * 86_400_000 + 3_600_000), "19d ago");
    }

    #[test]
    fn iso_ages_parse_and_reject_garbage() {
        let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(ago_iso("2023-11-14T22:03:20Z", now).as_deref(), Some("10 min ago"));
        assert_eq!(ago_iso("not a time", now), None);
    }

    #[test]
    fn cadences_use_the_largest_whole_unit() {
        assert_eq!(cadence(30), "30 s");
        assert_eq!(cadence(300), "5 min");
        assert_eq!(cadence(3600), "1 h");
        assert_eq!(cadence(90), "90 s");
    }
}
