//! `history-share auth`. Runs the Tumblr OAuth2 authorization-code flow so
//! the user never has to hand-copy a bearer token:
//!
//!   1. read the app's consumer key/secret from the config,
//!   2. bind a one-shot loopback HTTP server on `localhost:<port>`,
//!   3. open the consent page in the browser (URL also printed),
//!   4. capture the `?code=…` redirect, checking the CSRF `state`,
//!   5. exchange the code for tokens via [`crate::oauth`], and
//!   6. write `tumblr_key` + refresh token + expiry back to the config.
//!
//! The callback is a single GET parsed by hand off a [`TcpListener`], so no
//! HTTP-server crate ships in the release binary (`hyper`'s server feature
//! stays a dev-dependency). Token-endpoint HTTP reuses the hyper client in
//! [`crate::oauth`], matching [`super::share::post_online`].

use std::io::{self, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::cli::args::Args;
use crate::cli::error::{AppError, EX_DATAERR, EX_IOERR, EX_NOINPUT, EX_UNAVAILABLE};
use crate::cli::json;
use crate::cli::output::Output;
use crate::config::{self, Config};
use crate::oauth;

/// How long to wait for the browser redirect before giving up.
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);

pub fn run(
    args: &Args,
    port: u16,
    no_browser: bool,
    force_login: bool,
    out: &Output,
) -> Result<(), AppError> {
    let mut cfg = load_config(args)?;
    let consumer_key = nonempty(&cfg.tumblr_consumer_key).ok_or_else(missing_app_creds)?;
    let consumer_secret = nonempty(&cfg.tumblr_consumer_secret).ok_or_else(missing_app_creds)?;

    let redirect_uri = format!("http://localhost:{port}/callback");
    let listener = TcpListener::bind(("localhost", port)).map_err(|e| {
        AppError::new(format!("could not bind localhost:{port}: {e}"), EX_IOERR)
            .hint("another process may be using that port; pass --port N to pick another")
            .hint("the port must match a redirect URL registered on your Tumblr app")
    })?;

    let state = oauth::random_state();
    let url = authorize_url(consumer_key, &redirect_uri, &state, force_login);

    out.info(format!(
        "registered redirect URL must be {} on your Tumblr app",
        out.path(&redirect_uri)
    ));
    if no_browser {
        out.info("open this URL to authorize:");
    } else {
        match open_browser(&url) {
            Ok(()) => out.info("opened your browser to authorize. If it didn't open, visit:"),
            Err(_) => out.info("couldn't open a browser automatically. Visit this URL:"),
        }
    }
    // The URL itself goes to stdout so it survives `| pbcopy` and is easy to
    // copy even when status lines are noisy.
    out.data(&url);
    out.info(format!(
        "waiting up to {}s for authorization on {}...",
        CALLBACK_TIMEOUT.as_secs(),
        out.path(&redirect_uri)
    ));

    let code = match await_callback(&listener, &state) {
        Ok(Callback::Code(code)) => code,
        Ok(Callback::Denied(reason)) => {
            return Err(AppError::new(
                format!("authorization was denied (tumblr said: {reason})"),
                EX_NOINPUT,
            )
            .hint("approve the `write` and `offline_access` scopes to let history-share post"));
        }
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            return Err(AppError::new(
                "timed out waiting for the authorization redirect",
                EX_UNAVAILABLE,
            )
            .hint("complete the consent page in your browser, then re-run `history-share auth`"));
        }
        Err(e) => {
            return Err(AppError::new(
                format!("error waiting for the authorization redirect: {e}"),
                EX_IOERR,
            ));
        }
    };

    out.verbose("authorization code received; exchanging for an access token");
    let tokens = oauth::exchange_code(consumer_key, consumer_secret, &code, &redirect_uri)
        .map_err(token_error)?;

    cfg.tumblr_token_expires = tokens.expires_at(config::now_unix());
    cfg.tumblr_key = tokens.access_token;
    if !tokens.refresh_token.is_empty() {
        cfg.tumblr_refresh_token = tokens.refresh_token;
    }

    config::save(&args.config_path, &cfg).map_err(|e| {
        AppError::new(
            format!(
                "got a token but couldn't save it to {}: {e}",
                args.config_path.display()
            ),
            EX_IOERR,
        )
    })?;

    emit_success(&cfg, out);
    Ok(())
}

/// Either we got an authorization code, or the provider reported a denial.
#[derive(Debug)]
enum Callback {
    Code(String),
    Denied(String),
}

/// Poll the loopback listener until the OAuth redirect arrives, ignoring
/// stray requests (favicons, probes) on other paths. Times out after
/// [`CALLBACK_TIMEOUT`] (surfaced as [`io::ErrorKind::TimedOut`]).
fn await_callback(listener: &TcpListener, expected_state: &str) -> io::Result<Callback> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).ok();
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                if let Some(outcome) = handle_request(&mut stream, expected_state)? {
                    return Ok(outcome);
                }
                // Not the callback path; keep waiting for the real redirect.
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "callback timed out",
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Read one HTTP request, answer with a human-friendly page, and return the
/// parsed callback. `Ok(None)` means "not the callback path, keep waiting".
/// A `state` mismatch is a hard error (possible CSRF / stale tab).
fn handle_request<S: Read + Write>(
    stream: &mut S,
    expected_state: &str,
) -> io::Result<Option<Callback>> {
    let mut buf = [0u8; 8192];
    let n = stream.read(&mut buf).unwrap_or(0);
    let request = String::from_utf8_lossy(&buf[..n]);

    let Some(target) = request_target(&request) else {
        respond(stream, "400 Bad Request", "Malformed request.");
        return Ok(None);
    };
    let (path, query) = split_target(target);
    if path != "/callback" {
        respond(
            stream,
            "404 Not Found",
            "Nothing here. You can close this tab.",
        );
        return Ok(None);
    }

    let params = parse_query(query);
    if let Some(err) = param(&params, "error") {
        respond(
            stream,
            "200 OK",
            "Authorization failed. Return to the terminal — you can close this tab.",
        );
        return Ok(Some(Callback::Denied(err)));
    }

    match param(&params, "state") {
        Some(s) if s == expected_state => {}
        _ => {
            respond(
                stream,
                "400 Bad Request",
                "State mismatch — ignoring this request for safety.",
            );
            return Err(io::Error::other(
                "redirect `state` did not match (possible CSRF or a stale browser tab)",
            ));
        }
    }

    let Some(code) = param(&params, "code") else {
        respond(
            stream,
            "400 Bad Request",
            "No authorization code in the redirect.",
        );
        return Err(io::Error::other(
            "redirect did not include an authorization code",
        ));
    };

    respond(
        stream,
        "200 OK",
        "Authorized! history-share has your token. You can close this tab.",
    );
    Ok(Some(Callback::Code(code)))
}

/// Build the consent URL the user (or browser) opens.
fn authorize_url(client_id: &str, redirect_uri: &str, state: &str, force_login: bool) -> String {
    let mut url = format!(
        "{base}?client_id={cid}&response_type=code&scope={scope}&state={state}&redirect_uri={redir}",
        base = oauth::AUTHORIZE_URL,
        cid = oauth::percent_encode(client_id),
        scope = oauth::percent_encode(oauth::SCOPE),
        state = oauth::percent_encode(state),
        redir = oauth::percent_encode(redirect_uri),
    );
    if force_login {
        url.push_str("&force_login=true");
    }
    url
}

/// The request target (path + query) from the HTTP request line
/// `GET /callback?… HTTP/1.1`.
fn request_target(request: &str) -> Option<&str> {
    request.lines().next()?.split_whitespace().nth(1)
}

/// Split a request target into (path, query-without-`?`).
fn split_target(target: &str) -> (&str, &str) {
    match target.split_once('?') {
        Some((path, query)) => (path, query),
        None => (target, ""),
    }
}

/// Parse a `a=1&b=2` query string into decoded key/value pairs.
fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (url_decode(k), url_decode(v))
        })
        .collect()
}

fn param(params: &[(String, String)], key: &str) -> Option<String> {
    params
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
}

/// Decode an `application/x-www-form-urlencoded` component: `+` -> space,
/// `%XX` -> byte. Invalid escapes are passed through verbatim.
fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Write a minimal HTML response and flush. Best-effort: the user has
/// already redirected, so a broken pipe here doesn't affect the token.
fn respond<S: Write>(stream: &mut S, status: &str, message: &str) {
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>history-share</title></head>\
         <body style=\"font-family:system-ui,sans-serif;max-width:32rem;margin:4rem auto;padding:0 1rem\">\
         <h1>history-share</h1><p>{message}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {len}\r\n\
         Connection: close\r\n\
         \r\n\
         {html}",
        len = html.len(),
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

/// Best-effort "open this URL in the default browser" per platform.
fn open_browser(url: &str) -> io::Result<()> {
    let mut cmd = browser_command(url);
    let status = cmd.stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other("browser launcher exited non-zero"))
    }
}

fn browser_command(url: &str) -> Command {
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("open");
        c.arg(url);
        c
    }
    #[cfg(target_os = "windows")]
    {
        let mut c = Command::new("cmd");
        // Empty title arg so a quoted URL isn't mistaken for the window title.
        c.args(["/C", "start", "", url]);
        c
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    }
}

fn nonempty(s: &str) -> Option<&str> {
    let t = s.trim();
    (!t.is_empty()).then_some(t)
}

fn load_config(args: &Args) -> Result<Config, AppError> {
    match config::load(&args.config_path) {
        Ok(c) => Ok(c),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(AppError::new(
            format!("no config at {}", args.config_path.display()),
            EX_NOINPUT,
        )
        .hint("run `history-share init` to create a starter template, then add your app creds")),
        Err(e) => Err(AppError::new(
            format!("read config {}: {e}", args.config_path.display()),
            EX_DATAERR,
        )),
    }
}

fn missing_app_creds() -> AppError {
    AppError::new(
        "tumblr_consumer_key / tumblr_consumer_secret are not set in config",
        EX_NOINPUT,
    )
    .hint("register an app at https://www.tumblr.com/oauth/apps")
    .hint("  Application Name:        history-share (any name)")
    .hint("  Application Website:     your blog URL, or this project's repo")
    .hint("  Application Description: e.g. \"Shares my recent browser searches to my blog.\"")
    .hint("  Default callback URL:    http://localhost:8080/callback")
    .hint("  OAuth2 redirect URLs:    http://localhost:8080/callback")
    .hint("copy the app's consumer key + secret into tumblr_consumer_key / tumblr_consumer_secret, then re-run")
}

/// Map a token-exchange `io::Error` (shaped `http <code> <reason>`) to an
/// actionable auth error. Unlike posting, a 400/401 here almost always
/// means bad app creds or a redirect-URL mismatch.
fn token_error(e: io::Error) -> AppError {
    let msg = e.to_string();
    let err = AppError::new(format!("token exchange failed: {msg}"), EX_UNAVAILABLE);
    if msg.contains("400") || msg.contains("401") || msg.contains("403") {
        err.hint("check tumblr_consumer_key / tumblr_consumer_secret")
            .hint("and that the redirect URL registered on your app matches exactly")
    } else if msg.contains("access_token") {
        err.hint("Tumblr returned a response without a token; re-run `history-share auth`")
    } else {
        err.hint("check your network connection, then re-run `history-share auth`")
    }
}

fn emit_success(cfg: &Config, out: &Output) {
    if out.is_json() {
        out.data(format!(
            r#"{{"authenticated":true,"blog":{},"has_refresh_token":{},"expires":{}}}"#,
            json::string(&cfg.tumblr_blog),
            !cfg.tumblr_refresh_token.is_empty(),
            cfg.tumblr_token_expires,
        ));
    } else {
        out.success("authorized — saved access token to your config");
        if cfg.tumblr_refresh_token.is_empty() {
            out.warn("no refresh token granted; you'll need to re-run `auth` when it expires");
        } else {
            out.info("a refresh token was saved; expired tokens renew automatically");
        }
        if cfg.tumblr_blog.trim().is_empty() {
            out.info("set tumblr_blog in your config, then run `history-share` to post");
        } else {
            out.info("run `history-share` to post");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_has_all_required_params() {
        let url = authorize_url("CID", "http://localhost:8080/callback", "xyz", false);
        assert!(url.starts_with("https://www.tumblr.com/oauth2/authorize?"));
        assert!(url.contains("client_id=CID"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("scope=write%20offline_access"));
        assert!(url.contains("state=xyz"));
        assert!(url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A8080%2Fcallback"));
        assert!(!url.contains("force_login"));
    }

    #[test]
    fn authorize_url_adds_force_login_when_requested() {
        let url = authorize_url("CID", "http://localhost:8080/callback", "xyz", true);
        assert!(url.contains("&force_login=true"));
    }

    #[test]
    fn request_target_extracts_path_and_query() {
        let req = "GET /callback?code=abc&state=xyz HTTP/1.1\r\nHost: localhost\r\n\r\n";
        assert_eq!(request_target(req), Some("/callback?code=abc&state=xyz"));
    }

    #[test]
    fn request_target_handles_empty_request() {
        assert_eq!(request_target(""), None);
    }

    #[test]
    fn split_target_separates_path_from_query() {
        assert_eq!(split_target("/callback?a=1&b=2"), ("/callback", "a=1&b=2"));
        assert_eq!(split_target("/favicon.ico"), ("/favicon.ico", ""));
    }

    #[test]
    fn parse_query_decodes_pairs() {
        let params = parse_query("code=ab%2Fcd&state=xyz&empty=");
        assert_eq!(param(&params, "code").as_deref(), Some("ab/cd"));
        assert_eq!(param(&params, "state").as_deref(), Some("xyz"));
        assert_eq!(param(&params, "empty").as_deref(), Some(""));
        assert!(param(&params, "missing").is_none());
    }

    #[test]
    fn url_decode_handles_plus_percent_and_passthrough() {
        assert_eq!(url_decode("a+b"), "a b");
        assert_eq!(url_decode("a%20b"), "a b");
        assert_eq!(url_decode("100%"), "100%"); // dangling percent, untouched
        assert_eq!(url_decode("plain"), "plain");
    }

    #[test]
    fn handle_request_returns_code_on_matching_state() {
        let mut io = MockStream::new("GET /callback?code=THECODE&state=good HTTP/1.1\r\n\r\n");
        let outcome = handle_request(&mut io, "good").unwrap();
        match outcome {
            Some(Callback::Code(c)) => assert_eq!(c, "THECODE"),
            _ => panic!("expected a code"),
        }
        assert!(io.written().contains("200 OK"));
    }

    #[test]
    fn handle_request_rejects_state_mismatch() {
        let mut io = MockStream::new("GET /callback?code=THECODE&state=bad HTTP/1.1\r\n\r\n");
        let err = handle_request(&mut io, "good").unwrap_err();
        assert!(err.to_string().contains("state"));
        assert!(io.written().contains("400"));
    }

    #[test]
    fn handle_request_surfaces_provider_denial() {
        let mut io =
            MockStream::new("GET /callback?error=access_denied&state=good HTTP/1.1\r\n\r\n");
        match handle_request(&mut io, "good").unwrap() {
            Some(Callback::Denied(r)) => assert_eq!(r, "access_denied"),
            _ => panic!("expected a denial"),
        }
    }

    #[test]
    fn handle_request_ignores_other_paths() {
        let mut io = MockStream::new("GET /favicon.ico HTTP/1.1\r\n\r\n");
        assert!(handle_request(&mut io, "good").unwrap().is_none());
        assert!(io.written().contains("404"));
    }

    /// An in-memory `Read + Write` so request parsing is testable without
    /// a real socket.
    struct MockStream {
        input: io::Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl MockStream {
        fn new(request: &str) -> Self {
            Self {
                input: io::Cursor::new(request.as_bytes().to_vec()),
                output: Vec::new(),
            }
        }
        fn written(&self) -> String {
            String::from_utf8_lossy(&self.output).into_owned()
        }
    }

    impl Read for MockStream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for MockStream {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}
