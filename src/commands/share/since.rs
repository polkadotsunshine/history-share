//! Human-readable rendering of the `--since` scan window. Used by
//! `read_history()` to build the "scanning Firefox history from ..." line.

use crate::config::SinceWindow;

pub(super) fn describe(last_used: i64, window: SinceWindow, now: i64) -> String {
    if last_used <= 0 {
        return "the past 24 hours (first run)".into();
    }
    let ago = (now - last_used).max(0);
    match window {
        // last_used more recent than the requested cap: scan from last_used.
        SinceWindow::Within(d) if ago <= d => {
            format!("the last run, {}", format_ago(ago))
        }
        SinceWindow::Within(d) => format!(
            "the past {} (last run was {}; pass --since last-run to include all of it)",
            format_duration(d),
            format_ago(ago),
        ),
        SinceWindow::LastRun => format!("the last run, {}", format_ago(ago)),
    }
}

fn format_ago(secs_ago: i64) -> String {
    let s = secs_ago.max(0);
    if s < 60 {
        return "moments ago".into();
    }
    let (n, unit) = if s < 3_600 {
        (s / 60, "minute")
    } else if s < 86_400 {
        (s / 3_600, "hour")
    } else {
        (s / 86_400, "day")
    };
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{plural} ago")
}

fn format_duration(secs: i64) -> String {
    let s = secs.max(0);
    let (n, unit) = if s % 604_800 == 0 && s >= 604_800 {
        (s / 604_800, "week")
    } else if s % 86_400 == 0 && s >= 86_400 {
        (s / 86_400, "day")
    } else if s % 3_600 == 0 && s >= 3_600 {
        (s / 3_600, "hour")
    } else {
        return format!("{s} seconds");
    };
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{plural}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_ago_moments_and_negative_clamps() {
        assert_eq!(format_ago(0), "moments ago");
        assert_eq!(format_ago(30), "moments ago");
        assert_eq!(format_ago(-5), "moments ago");
    }

    #[test]
    fn format_ago_buckets() {
        assert_eq!(format_ago(120), "2 minutes ago");
        assert_eq!(format_ago(7_200), "2 hours ago");
        assert_eq!(format_ago(172_800), "2 days ago");
    }

    #[test]
    fn format_ago_singular_drops_plural_s() {
        assert_eq!(format_ago(60), "1 minute ago");
        assert_eq!(format_ago(3_600), "1 hour ago");
        assert_eq!(format_ago(86_400), "1 day ago");
    }

    fn one_day() -> SinceWindow {
        SinceWindow::Within(86_400)
    }

    #[test]
    fn describe_first_run() {
        assert!(describe(0, one_day(), 100).contains("first run"));
    }

    #[test]
    fn describe_within_day_does_not_mention_cap() {
        let now = 86_400 * 100;
        let last = now - 3_600;
        let s = describe(last, one_day(), now);
        assert!(s.contains("last run"));
        assert!(!s.contains("--since"));
    }

    #[test]
    fn describe_capped_mentions_override() {
        let now = 86_400 * 100;
        let last = now - 5 * 86_400;
        let s = describe(last, one_day(), now);
        assert!(s.contains("past 1 day"));
        assert!(s.contains("--since last-run"));
    }

    #[test]
    fn describe_within_three_days_uses_three_days() {
        let now = 86_400 * 100;
        let last = now - 10 * 86_400;
        let s = describe(last, SinceWindow::Within(3 * 86_400), now);
        assert!(s.contains("past 3 days"));
    }

    #[test]
    fn describe_last_run_uncapped() {
        let now = 86_400 * 100;
        let last = now - 5 * 86_400;
        let s = describe(last, SinceWindow::LastRun, now);
        assert!(s.contains("last run"));
        assert!(!s.contains("past"));
    }
}
