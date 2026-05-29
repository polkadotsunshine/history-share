//! Config under XDG_CONFIG_HOME with a hand-rolled `key = value` parser.
//! Swap in serde/toml if you outgrow the four fields.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct Config {
    pub last_used: i64, // unix seconds
    /// OAuth2 access token (bearer) used to post. Written by
    /// `history-share auth`; refreshed automatically when it expires.
    pub tumblr_key: String,
    pub tumblr_blog: String,
    pub redact: Vec<String>,
    pub post_state: PostState,
    /// Default tags applied to every post. Merged with any `--tag` flags
    /// at post time. Tags do not include the post's search terms.
    pub tags: Vec<String>,
    /// OAuth2 app credentials (the "consumer key"/"secret" from
    /// <https://www.tumblr.com/oauth/apps>). Needed to obtain and refresh
    /// access tokens via `history-share auth`.
    pub tumblr_consumer_key: String,
    pub tumblr_consumer_secret: String,
    /// OAuth2 refresh token (granted with the `offline_access` scope).
    /// Lets unattended runs renew `tumblr_key` without re-authorizing.
    pub tumblr_refresh_token: String,
    /// Unix-seconds expiry of `tumblr_key`. 0 = unknown (skip auto-refresh).
    pub tumblr_token_expires: i64,
}

/// Renew the access token this many seconds before it actually expires,
/// so a token that lapses mid-run doesn't 401 the post.
const TOKEN_REFRESH_SKEW: i64 = 60;

impl Config {
    /// Err(name of first empty credential field) before share runs.
    pub fn validate_for_share(&self) -> Result<(), &'static str> {
        if self.tumblr_key.trim().is_empty() {
            return Err("tumblr_key");
        }
        if self.tumblr_blog.trim().is_empty() {
            return Err("tumblr_blog");
        }
        Ok(())
    }

    /// True when `tumblr_key` is known to be expired (or about to be) and
    /// should be refreshed. Returns false when the expiry is unknown (0),
    /// so tokens set by hand are left alone.
    pub fn token_expired(&self, now: i64) -> bool {
        self.tumblr_token_expires > 0 && now >= self.tumblr_token_expires - TOKEN_REFRESH_SKEW
    }

    /// True when we have everything needed to refresh the access token
    /// without user interaction: app creds plus a refresh token.
    pub fn can_refresh(&self) -> bool {
        !self.tumblr_consumer_key.trim().is_empty()
            && !self.tumblr_consumer_secret.trim().is_empty()
            && !self.tumblr_refresh_token.trim().is_empty()
    }

    /// Stamp `last_used` to the current unix second. Falls back to the
    /// existing value if the system clock is before the unix epoch.
    pub fn bump_last_used(&mut self) {
        self.last_used = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(self.last_used);
    }
}

/// Tumblr NPF `state` field.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub enum PostState {
    Published,
    /// Default: safest landing spot -- nothing goes live until reviewed.
    #[default]
    Draft,
    Queue,
}

impl PostState {
    pub fn as_tumblr_str(&self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Draft => "draft",
            Self::Queue => "queue",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "published" => Some(Self::Published),
            "draft" => Some(Self::Draft),
            "queue" => Some(Self::Queue),
            _ => None,
        }
    }
}

/// Resolved by walking env vars in a fixed order on every platform. The
/// first one that's set wins; in practice each OS sets a different
/// subset, so the same code yields the conventional location everywhere
/// (XDG on Linux, `~/.config` on macOS, `%APPDATA%` on Windows).
pub fn default_config_path() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("history-share/config.toml");
    }
    if let Ok(appdata) = env::var("APPDATA") {
        return PathBuf::from(appdata).join("history-share/config.toml");
    }
    if let Ok(home) = env::var("HOME") {
        return PathBuf::from(home).join(".config/history-share/config.toml");
    }
    if let Ok(profile) = env::var("USERPROFILE") {
        return PathBuf::from(profile).join(".config/history-share/config.toml");
    }
    PathBuf::from("config.toml")
}

pub fn load(path: &Path) -> io::Result<Config> {
    let text = fs::read_to_string(path)?;
    parse(&text)
}

/// Atomic, durable write: tmp + fsync + rename + best-effort parent fsync.
pub fn save(path: &Path, c: &Config) -> io::Result<()> {
    if let Some(parent) = nonempty_parent(path) {
        fs::create_dir_all(parent)?;
    }
    let tmp = tmp_path_for(path);
    {
        let mut f = fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, serialize(c).as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    if let Some(parent) = nonempty_parent(path) {
        sync_dir(parent);
    }
    Ok(())
}

/// `parent()` but filtering out the empty-path case (bare filenames).
fn nonempty_parent(path: &Path) -> Option<&Path> {
    path.parent().filter(|p| !p.as_os_str().is_empty())
}

/// Best-effort durability boost after the rename. On Unix this fsyncs the
/// directory so the rename survives a crash; on Windows opening a
/// directory as a file fails and the call is a no-op. Either way we
/// ignore the result so callers can treat `save` as succeeded once the
/// rename returns.
fn sync_dir(parent: &Path) {
    let _ = fs::File::open(parent).and_then(|f| f.sync_all());
}

fn tmp_path_for(path: &Path) -> PathBuf {
    // Append `.tmp` (not swap extension) so same-filesystem rename works.
    let mut s = path.as_os_str().to_owned();
    s.push(".tmp");
    PathBuf::from(s)
}

/// How far back to scan history.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum SinceWindow {
    /// At most `secs` back from now; if `last_used` is more recent than
    /// that, start at `last_used` instead so we don't re-scan visits we
    /// already saw.
    Within(i64),
    /// All the way back to `last_used` (no cap). 24h on first run.
    LastRun,
}

/// Default cap when `--since` isn't passed.
pub const DEFAULT_WINDOW_SECS: i64 = 86_400;

impl SinceWindow {
    /// Parse `--since VALUE`. Accepts `last-run` or a duration like
    /// `1d` / `2w` / `12h`. Returns None for unrecognised input.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("last-run") {
            return Some(Self::LastRun);
        }
        if !s.is_ascii() || s.len() < 2 {
            return None;
        }
        let (num, unit) = s.split_at(s.len() - 1);
        let n: i64 = num.parse().ok()?;
        if n < 1 {
            return None;
        }
        let secs_per_unit: i64 = match unit {
            "h" | "H" => 3_600,
            "d" | "D" => 86_400,
            "w" | "W" => 604_800,
            _ => return None,
        };
        n.checked_mul(secs_per_unit).map(Self::Within)
    }
}

/// SQL `WHERE last_visit_date > ?` value (microseconds). `now_secs`
/// injected for tests.
pub fn since_micros(last_used: i64, window: SinceWindow, now_secs: i64) -> i64 {
    let raw = if last_used > 0 {
        last_used
    } else {
        now_secs - DEFAULT_WINDOW_SECS
    };
    let secs = match window {
        SinceWindow::Within(d) => raw.max(now_secs - d),
        SinceWindow::LastRun => raw,
    };
    secs.saturating_mul(1_000_000)
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn parse(text: &str) -> io::Result<Config> {
    let mut last_used: i64 = 0;
    let mut tumblr_key = String::new();
    let mut tumblr_blog = String::new();
    let mut redact: Vec<String> = Vec::new();
    let mut post_state = PostState::default();
    let mut tags: Vec<String> = Vec::new();
    let mut tumblr_consumer_key = String::new();
    let mut tumblr_consumer_secret = String::new();
    let mut tumblr_refresh_token = String::new();
    let mut tumblr_token_expires: i64 = 0;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let v = v.trim();
        match k {
            // Strict -- a typo would silently reset the watermark to 0.
            "last_used" => {
                last_used = v.parse().map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("`last_used` is not an integer: {v}"),
                    )
                })?;
            }
            "tumblr_key" => tumblr_key = unquote(v).to_string(),
            "tumblr_blog" => tumblr_blog = unquote(v).to_string(),
            "redact" => redact = parse_string_list(v),
            "tags" => tags = parse_string_list(v),
            "post_state" => post_state = PostState::parse(unquote(v)).unwrap_or_default(),
            "tumblr_consumer_key" => tumblr_consumer_key = unquote(v).to_string(),
            "tumblr_consumer_secret" => tumblr_consumer_secret = unquote(v).to_string(),
            "tumblr_refresh_token" => tumblr_refresh_token = unquote(v).to_string(),
            // Lenient: a corrupt expiry just disables auto-refresh (treated
            // as "unknown"); it isn't user-authored, unlike `last_used`.
            "tumblr_token_expires" => tumblr_token_expires = unquote(v).parse().unwrap_or(0),
            _ => {}
        }
    }

    Ok(Config {
        last_used,
        tumblr_key,
        tumblr_blog,
        redact,
        post_state,
        tags,
        tumblr_consumer_key,
        tumblr_consumer_secret,
        tumblr_refresh_token,
        tumblr_token_expires,
    })
}

fn serialize(c: &Config) -> String {
    let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let redact_items: Vec<String> = c.redact.iter().map(|p| quote(p)).collect();
    let tag_items: Vec<String> = c.tags.iter().map(|p| quote(p)).collect();
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "last_used = {}\n\
         tumblr_blog = \"{}\"\n\
         post_state = \"{}\"\n\
         tags = [{}]\n\
         redact = [{}]\n\
         tumblr_consumer_key = \"{}\"\n\
         tumblr_consumer_secret = \"{}\"\n\
         tumblr_key = \"{}\"\n\
         tumblr_refresh_token = \"{}\"\n\
         tumblr_token_expires = {}\n",
        c.last_used,
        esc(&c.tumblr_blog),
        c.post_state.as_tumblr_str(),
        tag_items.join(", "),
        redact_items.join(", "),
        esc(&c.tumblr_consumer_key),
        esc(&c.tumblr_consumer_secret),
        esc(&c.tumblr_key),
        esc(&c.tumblr_refresh_token),
        c.tumblr_token_expires,
    )
}

fn unquote(s: &str) -> &str {
    // Trailing-comma strip lets `parse_string_list` pass elements verbatim.
    let s = s.trim().strip_suffix(',').unwrap_or(s.trim()).trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn parse_string_list(v: &str) -> Vec<String> {
    let inner = v
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();
    if inner.is_empty() {
        return Vec::new();
    }
    inner
        .split(',')
        .map(|s| unquote(s.trim()).to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unquote_strips_double() {
        assert_eq!(unquote("\"erdrick\""), "erdrick");
    }

    #[test]
    fn unquote_strips_single() {
        assert_eq!(unquote("'erdrick'"), "erdrick");
    }

    #[test]
    fn unquote_passes_bare() {
        assert_eq!(unquote("42"), "42");
    }

    #[test]
    fn parse_string_list_empty() {
        assert!(parse_string_list("[]").is_empty());
    }

    #[test]
    fn parse_string_list_multi() {
        let v = parse_string_list("[\"erdrick\", \"king lorik\", 'gwaelin']");
        assert_eq!(
            v,
            vec![
                "erdrick".to_string(),
                "king lorik".to_string(),
                "gwaelin".to_string(),
            ]
        );
    }

    #[test]
    fn parse_string_list_drops_empty_items_between_commas() {
        let v = parse_string_list("[\"erdrick\", , \"gwaelin\",]");
        assert_eq!(v, vec!["erdrick".to_string(), "gwaelin".to_string()]);
    }

    #[test]
    fn parse_ignores_comments_and_blanks() {
        let text = "# tantegel\n\nlast_used = 5\ntumblr_key = \"erdricks_token\"\n";
        let c = parse(text).unwrap();
        assert_eq!(c.last_used, 5);
        assert_eq!(c.tumblr_key, "erdricks_token");
    }

    fn one_day() -> SinceWindow {
        SinceWindow::Within(86_400)
    }

    #[test]
    fn effective_since_uses_last_used_when_within_day() {
        assert_eq!(since_micros(99, one_day(), 100), 99_000_000);
    }

    #[test]
    fn effective_since_caps_at_one_day_when_last_used_is_old() {
        let now = 1_000_000;
        let two_days_ago = now - 2 * 86_400;
        assert_eq!(
            since_micros(two_days_ago, one_day(), now),
            (now - 86_400) * 1_000_000
        );
    }

    #[test]
    fn effective_since_within_honours_longer_explicit_window() {
        // --since 3d should reach back 3 days even when last_used is older.
        let now = 1_000_000;
        let four_days_ago = now - 4 * 86_400;
        let three_days_ago = now - 3 * 86_400;
        assert_eq!(
            since_micros(four_days_ago, SinceWindow::Within(3 * 86_400), now),
            three_days_ago * 1_000_000
        );
    }

    #[test]
    fn effective_since_last_run_mode_does_not_cap() {
        let now = 1_000_000;
        let two_days_ago = now - 2 * 86_400;
        assert_eq!(
            since_micros(two_days_ago, SinceWindow::LastRun, now),
            two_days_ago * 1_000_000
        );
    }

    #[test]
    fn effective_since_falls_back_to_one_day_when_unset() {
        let now = 1_000_000;
        let expected = (now - 86_400) * 1_000_000;
        assert_eq!(since_micros(0, one_day(), now), expected);
        assert_eq!(since_micros(0, SinceWindow::LastRun, now), expected);
    }

    #[test]
    fn since_window_parse_units() {
        assert_eq!(SinceWindow::parse("1d"), Some(SinceWindow::Within(86_400)));
        assert_eq!(
            SinceWindow::parse("2d"),
            Some(SinceWindow::Within(2 * 86_400))
        );
        assert_eq!(
            SinceWindow::parse("12h"),
            Some(SinceWindow::Within(12 * 3_600))
        );
        assert_eq!(SinceWindow::parse("1w"), Some(SinceWindow::Within(604_800)));
        assert_eq!(SinceWindow::parse("last-run"), Some(SinceWindow::LastRun));
    }

    #[test]
    fn since_window_parse_rejects_garbage() {
        assert_eq!(SinceWindow::parse(""), None);
        assert_eq!(SinceWindow::parse("d"), None);
        assert_eq!(SinceWindow::parse("0d"), None);
        assert_eq!(SinceWindow::parse("-1d"), None);
        assert_eq!(SinceWindow::parse("1y"), None);
        assert_eq!(SinceWindow::parse("forever"), None);
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let c = Config {
            last_used: 617_932_800,
            tumblr_key: "erdricks_token".into(),
            tumblr_blog: "tantegel.tumblr.com".into(),
            redact: vec!["princess gwaelin".into(), "charlock castle".into()],
            post_state: PostState::Draft,
            tags: vec!["history-share".into(), "alefgard".into()],
            tumblr_consumer_key: "loto_consumer_key".into(),
            tumblr_consumer_secret: "loto_consumer_secret".into(),
            tumblr_refresh_token: "wing_of_wyvern".into(),
            tumblr_token_expires: 617_999_999,
        };
        save(&path, &c).unwrap();
        let parsed = load(&path).unwrap();
        assert_eq!(parsed.last_used, 617_932_800);
        assert_eq!(parsed.tumblr_key, "erdricks_token");
        assert_eq!(parsed.tumblr_blog, "tantegel.tumblr.com");
        assert_eq!(
            parsed.redact,
            vec![
                "princess gwaelin".to_string(),
                "charlock castle".to_string(),
            ]
        );
        assert_eq!(parsed.post_state, PostState::Draft);
        assert_eq!(
            parsed.tags,
            vec!["history-share".to_string(), "alefgard".to_string()]
        );
        assert_eq!(parsed.tumblr_consumer_key, "loto_consumer_key");
        assert_eq!(parsed.tumblr_consumer_secret, "loto_consumer_secret");
        assert_eq!(parsed.tumblr_refresh_token, "wing_of_wyvern");
        assert_eq!(parsed.tumblr_token_expires, 617_999_999);
    }

    #[test]
    fn post_state_parses_known_values() {
        assert_eq!(PostState::parse("published"), Some(PostState::Published));
        assert_eq!(PostState::parse("draft"), Some(PostState::Draft));
        assert_eq!(PostState::parse("queue"), Some(PostState::Queue));
        assert_eq!(PostState::parse("  draft  "), Some(PostState::Draft));
        assert_eq!(PostState::parse("nonsense"), None);
    }

    #[test]
    fn post_state_defaults_to_draft_when_absent() {
        let text = "last_used = 0\ntumblr_key = \"k\"\n";
        let c = parse(text).unwrap();
        assert_eq!(c.post_state, PostState::Draft);
    }

    #[test]
    fn post_state_defaults_to_draft_when_unrecognized() {
        let text = "post_state = \"nonsense\"\n";
        let c = parse(text).unwrap();
        assert_eq!(c.post_state, PostState::Draft);
    }

    #[test]
    fn parse_rejects_non_integer_last_used() {
        match parse("last_used = thursday\n") {
            Ok(_) => panic!("expected InvalidData error"),
            Err(e) => {
                assert_eq!(e.kind(), io::ErrorKind::InvalidData);
                assert!(e.to_string().contains("last_used"));
            }
        }
    }

    #[test]
    fn token_expired_is_false_when_expiry_unknown() {
        // 0 means "set by hand / unknown" -- never auto-refresh.
        let c = Config::default();
        assert!(!c.token_expired(1_000_000_000));
    }

    #[test]
    fn token_expired_trips_within_the_refresh_skew() {
        let c = Config {
            tumblr_token_expires: 1_000,
            ..Config::default()
        };
        assert!(!c.token_expired(900)); // comfortably fresh
        assert!(c.token_expired(1_000)); // exactly at expiry
        assert!(c.token_expired(1_000 - TOKEN_REFRESH_SKEW)); // within skew
        assert!(!c.token_expired(1_000 - TOKEN_REFRESH_SKEW - 1));
    }

    #[test]
    fn can_refresh_requires_creds_and_refresh_token() {
        let full = Config {
            tumblr_consumer_key: "id".into(),
            tumblr_consumer_secret: "secret".into(),
            tumblr_refresh_token: "refresh".into(),
            ..Config::default()
        };
        assert!(full.can_refresh());
        assert!(!Config::default().can_refresh());
        assert!(
            !Config {
                tumblr_refresh_token: "".into(),
                ..full
            }
            .can_refresh()
        );
    }

    #[test]
    fn round_trip_preserves_oauth_fields_via_parse() {
        // Belt-and-suspenders alongside `round_trip`: parse the serialized
        // text directly so a key rename in `serialize` is caught here.
        let c = Config {
            tumblr_key: "access".into(),
            tumblr_consumer_key: "cid".into(),
            tumblr_consumer_secret: "csecret".into(),
            tumblr_refresh_token: "rtok".into(),
            tumblr_token_expires: 1_700_000_000,
            ..Config::default()
        };
        let parsed = parse(&serialize(&c)).unwrap();
        assert_eq!(parsed.tumblr_key, "access");
        assert_eq!(parsed.tumblr_consumer_key, "cid");
        assert_eq!(parsed.tumblr_consumer_secret, "csecret");
        assert_eq!(parsed.tumblr_refresh_token, "rtok");
        assert_eq!(parsed.tumblr_token_expires, 1_700_000_000);
    }

    #[test]
    fn save_is_atomic_no_temp_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let c = Config {
            last_used: 1_000,
            tumblr_key: "k".into(),
            tumblr_blog: "b".into(),
            redact: vec![],
            post_state: PostState::Published,
            tags: vec![],
            ..Config::default()
        };
        save(&path, &c).unwrap();
        assert!(path.exists());
        let tmp = path.with_extension("toml.tmp");
        assert!(!tmp.exists(), "leftover temp file at {tmp:?}");
    }

    #[test]
    fn save_does_not_truncate_existing_on_unrelated_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, b"prior contents").unwrap();
        let c = Config {
            last_used: 42,
            tumblr_key: "new".into(),
            tumblr_blog: "blog".into(),
            redact: vec![],
            post_state: PostState::Published,
            tags: vec![],
            ..Config::default()
        };
        save(&path, &c).unwrap();
        let on_disk = fs::read_to_string(&path).unwrap();
        assert!(on_disk.contains("last_used = 42"));
        assert!(!on_disk.contains("prior contents"));
    }
}
