//! Typed errors with hints and sysexits(3) exit codes. Also-emitted but
//! not defined here: 0 (success) and 2 (clap usage error).

use std::io;

use crate::config::Config;

/// Malformed user data: unparseable config, `init` refusing to clobber.
pub(crate) const EX_DATAERR: u8 = 65;

/// Required input missing: no config, no Firefox profile, empty creds.
pub(crate) const EX_NOINPUT: u8 = 66;

/// External service failure: Tumblr network errors, 4xx, 5xx.
pub(crate) const EX_UNAVAILABLE: u8 = 69;

/// Filesystem I/O error: tempdir, places.sqlite copy, config writeback.
pub(crate) const EX_IOERR: u8 = 74;

pub struct AppError {
    pub message: String,
    pub hints: Vec<String>,
    pub code: u8,
}

impl AppError {
    pub fn new(message: impl Into<String>, code: u8) -> Self {
        Self {
            message: message.into(),
            hints: Vec::new(),
            code,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hints.push(hint.into());
        self
    }
}

pub fn missing_credentials(field: &'static str) -> AppError {
    let err = AppError::new(format!("`{field}` is empty in config"), EX_NOINPUT)
        .hint("run `history-share init` to create a template, then edit it");
    let err = if field == "tumblr_key" {
        err.hint("run `history-share auth` to authorize with Tumblr and obtain a token")
    } else {
        err
    };
    err.hint("or pass --dry-run to preview without posting")
}

/// Map a tumblr `io::Error` to an `AppError` with a targeted hint.
/// Errors are formatted upstream as `http <code> <reason>`.
pub fn from_tumblr(e: io::Error, cfg: &Config) -> AppError {
    let msg = e.to_string();
    let err = AppError::new(format!("tumblr: {msg}"), EX_UNAVAILABLE);
    let status = extract_http_status(&msg);
    match status {
        Some(401) | Some(403) => err.hint(
            "tumblr_key may be expired or invalid; re-run `history-share auth` to refresh it",
        ),
        Some(404) => err.hint(format!(
            "blog \"{}\" not found. Check tumblr_blog",
            cfg.tumblr_blog
        )),
        Some(429) => err.hint(
            "rate-limited by Tumblr. Wait a few minutes before retrying, or reduce post frequency",
        ),
        Some(s) if (500..600).contains(&s) => {
            err.hint("Tumblr is having a problem on their end; retry in a few minutes")
        }
        Some(400) => {
            err.hint("Tumblr rejected the request. Check --publish-on format and tumblr_blog")
        }
        _ if msg.contains("tumblr_key") || msg.contains("tumblr_blog") => {
            err.hint("set tumblr_key and tumblr_blog in your config (see --help)")
        }
        _ => err.hint("check your network connection, then retry"),
    }
}

/// Extract status from `... http <code> <reason>` messages. `None`
/// when the shape doesn't match (DNS/network errors).
fn extract_http_status(msg: &str) -> Option<u16> {
    let after = msg.find("http ").map(|i| i + "http ".len())?;
    let tail = &msg[after..];
    let end = tail
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(tail.len());
    tail[..end].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_error_new_has_no_hints() {
        let e = AppError::new("something catastrophic happened", EX_UNAVAILABLE);
        assert_eq!(e.message, "something catastrophic happened");
        assert_eq!(e.code, EX_UNAVAILABLE);
        assert!(e.hints.is_empty());
    }

    #[test]
    fn app_error_hint_chains_in_order() {
        let e = AppError::new("Dost thou know about Princess Gwaelin?", EX_NOINPUT)
            .hint("Half a year now hath passed since the Princess was kidnapped by the enemy.")
            .hint("Never does the King speak of it, but he must be suffering much.");
        assert_eq!(
            e.hints,
            vec![
                "Half a year now hath passed since the Princess was kidnapped by the enemy."
                    .to_string(),
                "Never does the King speak of it, but he must be suffering much.".to_string(),
            ]
        );
    }

    #[test]
    fn missing_credentials_names_field_and_hints_init() {
        let e = missing_credentials("tumblr_key");
        assert_eq!(e.code, EX_NOINPUT);
        assert!(e.message.contains("tumblr_key"));
        assert!(e.hints.iter().any(|h| h.contains("history-share init")));
        assert!(e.hints.iter().any(|h| h.contains("--dry-run")));
    }

    fn cfg_for_blog(blog: &str) -> Config {
        Config {
            tumblr_blog: blog.into(),
            ..Config::default()
        }
    }

    #[test]
    fn from_tumblr_401_hints_token_rotation() {
        let cfg = cfg_for_blog("tantegel.tumblr.com");
        let io_err = io::Error::other("http 401 Unauthorized: rotten bearer");
        let e = from_tumblr(io_err, &cfg);
        assert_eq!(e.code, EX_UNAVAILABLE);
        assert!(e.message.starts_with("tumblr:"));
        assert_eq!(e.hints.len(), 1);
        assert!(e.hints[0].contains("history-share auth"));
    }

    #[test]
    fn from_tumblr_403_also_hints_token_rotation() {
        let cfg = cfg_for_blog("tantegel.tumblr.com");
        let io_err = io::Error::other("http 403 Forbidden");
        let e = from_tumblr(io_err, &cfg);
        assert_eq!(e.hints.len(), 1);
        assert!(e.hints[0].contains("history-share auth"));
    }

    #[test]
    fn from_tumblr_404_names_the_missing_blog() {
        let cfg = cfg_for_blog("charlock.tumblr.com");
        let io_err = io::Error::other("http 404 Not Found");
        let e = from_tumblr(io_err, &cfg);
        assert_eq!(e.hints.len(), 1);
        assert!(e.hints[0].contains("charlock.tumblr.com"));
        assert!(e.hints[0].contains("tumblr_blog"));
    }

    #[test]
    fn from_tumblr_credential_message_hints_config_fields() {
        let cfg = cfg_for_blog("tantegel.tumblr.com");
        let io_err = io::Error::other("tumblr_key is empty");
        let e = from_tumblr(io_err, &cfg);
        assert_eq!(e.hints.len(), 1);
        assert!(e.hints[0].contains("tumblr_key"));
        assert!(e.hints[0].contains("tumblr_blog"));
    }

    #[test]
    fn from_tumblr_generic_falls_back_to_network_hint() {
        let cfg = cfg_for_blog("tantegel.tumblr.com");
        let io_err = io::Error::other("dns resolution failed: alefgard.local");
        let e = from_tumblr(io_err, &cfg);
        assert_eq!(e.hints.len(), 1);
        assert!(e.hints[0].contains("network"));
    }

    #[test]
    fn from_tumblr_429_hints_rate_limit() {
        let cfg = cfg_for_blog("tantegel.tumblr.com");
        let io_err = io::Error::other("http 429 Too Many Requests");
        let e = from_tumblr(io_err, &cfg);
        assert!(e.hints[0].contains("rate-limited"));
    }

    #[test]
    fn from_tumblr_5xx_hints_server_side() {
        let cfg = cfg_for_blog("tantegel.tumblr.com");
        let io_err = io::Error::other("http 503 Service Unavailable");
        let e = from_tumblr(io_err, &cfg);
        assert!(e.hints[0].contains("their end"));
    }

    #[test]
    fn from_tumblr_400_hints_request_shape() {
        let cfg = cfg_for_blog("tantegel.tumblr.com");
        let io_err = io::Error::other("http 400 Bad Request");
        let e = from_tumblr(io_err, &cfg);
        assert!(e.hints[0].contains("--publish-on") || e.hints[0].contains("tumblr_blog"));
    }

    #[test]
    fn extract_http_status_parses_well_formed_message() {
        assert_eq!(
            extract_http_status("tumblr: http 401 Unauthorized"),
            Some(401)
        );
        assert_eq!(
            extract_http_status("http 500 Internal Server Error"),
            Some(500)
        );
    }

    #[test]
    fn extract_http_status_ignores_unrelated_digits() {
        assert_eq!(
            extract_http_status("dns resolution failed: 192.0.2.1"),
            None
        );
        assert_eq!(extract_http_status("tumblr_key is empty"), None);
    }
}
