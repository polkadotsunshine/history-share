//! Tumblr OAuth2 protocol bits shared by the `auth` command and the
//! `share` pipeline: build the authorize URL, exchange an authorization
//! code for tokens, and refresh an expired access token.
//!
//! HTTP goes through hyper + hyper-tls, matching
//! [`crate::commands::share::post_online`]. The token endpoint returns a
//! small JSON object that we parse by hand (no serde), mirroring the emit
//! side in [`crate::cli::json`]. Errors surface as `io::Error` shaped
//! `http <code> <reason>` so callers can recognise the status.

use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_tls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;

/// Where the user grants consent (browser).
pub const AUTHORIZE_URL: &str = "https://www.tumblr.com/oauth2/authorize";

/// Where codes and refresh tokens are exchanged for access tokens.
pub const TOKEN_URL: &str = "https://api.tumblr.com/v2/oauth2/token";

/// Scopes requested: `write` to create posts, `offline_access` to receive
/// a refresh token so unattended runs can renew without re-authorizing.
pub const SCOPE: &str = "write offline_access";

/// A successful token-endpoint response.
#[derive(Debug)]
pub struct Tokens {
    pub access_token: String,
    /// Empty when the grant didn't include `offline_access`.
    pub refresh_token: String,
    /// Lifetime of `access_token` in seconds from issuance.
    pub expires_in: i64,
}

impl Tokens {
    /// Unix-second timestamp at which `access_token` expires, given the
    /// current time. 0 (unknown) when the endpoint omitted `expires_in`.
    pub fn expires_at(&self, now: i64) -> i64 {
        if self.expires_in > 0 {
            now.saturating_add(self.expires_in)
        } else {
            0
        }
    }
}

/// Exchange an authorization `code` (authorization-code grant) for tokens.
/// `redirect_uri` must match the one sent in the authorize request.
pub fn exchange_code(
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
) -> io::Result<Tokens> {
    let form = form_encode(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("redirect_uri", redirect_uri),
    ]);
    run(TOKEN_URL, form)
}

/// Trade a refresh token for a fresh access token (refresh-token grant).
/// Tumblr also returns a new refresh token, which the caller should store.
pub fn refresh(client_id: &str, client_secret: &str, refresh_token: &str) -> io::Result<Tokens> {
    let form = form_encode(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", client_id),
        ("client_secret", client_secret),
    ]);
    run(TOKEN_URL, form)
}

/// Drive one token request on a private current-thread runtime, mirroring
/// [`crate::commands::share::post_online::send`].
fn run(url: &str, form: String) -> io::Result<Tokens> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(io::Error::other)?;
    rt.block_on(token_request(url, form))
}

async fn token_request(url: &str, form: String) -> io::Result<Tokens> {
    let https = HttpsConnector::new();
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build(https);

    let req = Request::builder()
        .method(Method::POST)
        .uri(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .header(
            "User-Agent",
            concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")),
        )
        .body(Full::new(Bytes::from(form)))
        .map_err(io::Error::other)?;

    let res = client.request(req).await.map_err(io::Error::other)?;
    let status = res.status();
    let body = res
        .into_body()
        .collect()
        .await
        .map_err(io::Error::other)?
        .to_bytes();

    if !status.is_success() {
        // `http <code> <reason>` (see crate::cli::error::from_tumblr). The
        // body can echo the client_secret back, so it's left out of stderr.
        return Err(io::Error::other(format!(
            "http {} {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or(""),
        )));
    }
    parse_tokens(&String::from_utf8_lossy(&body))
}

/// Pull `access_token` / `refresh_token` / `expires_in` out of the JSON
/// response. A 2xx without an `access_token` is treated as a failure.
fn parse_tokens(body: &str) -> io::Result<Tokens> {
    let access_token = json_str(body, "access_token")
        .ok_or_else(|| io::Error::other("token response missing access_token"))?;
    Ok(Tokens {
        access_token,
        refresh_token: json_str(body, "refresh_token").unwrap_or_default(),
        expires_in: json_int(body, "expires_in").unwrap_or(0),
    })
}

/// Extract a string value for `"key"` from a flat JSON object. Handles the
/// `\"` `\\` `\n` `\r` `\t` and `\/` escapes Tumblr emits; good enough for
/// the handful of fields in a token response without pulling in serde.
fn json_str(body: &str, key: &str) -> Option<String> {
    let mut rest = value_start(body, key)?;
    let mut chars = rest.char_indices();
    // Expect an opening quote.
    match chars.next() {
        Some((_, '"')) => {}
        _ => return None,
    }
    rest = &rest[1..];
    let mut out = String::new();
    let mut iter = rest.chars();
    while let Some(c) = iter.next() {
        match c {
            '"' => return Some(out),
            '\\' => match iter.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None // unterminated string
}

/// Extract an integer value for `"key"` from a flat JSON object.
fn json_int(body: &str, key: &str) -> Option<i64> {
    let rest = value_start(body, key)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Slice starting just past the `"key" :` for a top-level field, with any
/// whitespace after the colon skipped.
fn value_start<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let at = body.find(&needle)? + needle.len();
    let after_key = &body[at..];
    let colon = after_key.find(':')? + 1;
    Some(after_key[colon..].trim_start())
}

/// `application/x-www-form-urlencoded` body from key/value pairs.
fn form_encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Percent-encode per RFC 3986: unreserved characters pass through, every
/// other byte becomes `%XX`. Used for both form bodies and the authorize
/// URL query, so spaces in the scope become `%20` (not `+`).
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// An unguessable `state` value for CSRF protection on the loopback
/// callback. Seeded from the OS via [`std::collections::hash_map::RandomState`]
/// (randomly keyed per process) mixed with the wall clock, so it needs no
/// extra RNG crate.
pub fn random_state() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut out = String::with_capacity(32);
    for salt in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u64(salt);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use hyper::body::Incoming;
    use hyper::server::conn::http1;
    use hyper::service::service_fn;
    use hyper::{Response, StatusCode};
    use hyper_util::rt::TokioIo;
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    #[test]
    fn percent_encode_keeps_unreserved_and_escapes_the_rest() {
        assert_eq!(percent_encode("erdrick-_.~"), "erdrick-_.~");
        assert_eq!(
            percent_encode("write offline_access"),
            "write%20offline_access"
        );
        assert_eq!(percent_encode("a/b=c&d"), "a%2Fb%3Dc%26d");
    }

    #[test]
    fn form_encode_joins_escaped_pairs() {
        let body = form_encode(&[("grant_type", "refresh_token"), ("code", "a b/c")]);
        assert_eq!(body, "grant_type=refresh_token&code=a%20b%2Fc");
    }

    #[test]
    fn json_str_extracts_and_unescapes() {
        let body = r#"{"access_token":"abc\/123","token_type":"bearer"}"#;
        assert_eq!(json_str(body, "access_token").as_deref(), Some("abc/123"));
        assert_eq!(json_str(body, "token_type").as_deref(), Some("bearer"));
        assert!(json_str(body, "refresh_token").is_none());
    }

    #[test]
    fn json_int_extracts_number() {
        let body = r#"{"expires_in": 2520, "id_token": false}"#;
        assert_eq!(json_int(body, "expires_in"), Some(2520));
        assert!(json_int(body, "missing").is_none());
    }

    #[test]
    fn parse_tokens_reads_full_response() {
        let body = r#"{"access_token":"AT","expires_in":2520,"refresh_token":"RT","scope":"write offline_access","token_type":"bearer"}"#;
        let t = parse_tokens(body).unwrap();
        assert_eq!(t.access_token, "AT");
        assert_eq!(t.refresh_token, "RT");
        assert_eq!(t.expires_in, 2520);
        assert_eq!(t.expires_at(1_000), 3_520);
    }

    #[test]
    fn parse_tokens_errors_without_access_token() {
        let err = parse_tokens(r#"{"error":"invalid_grant"}"#).unwrap_err();
        assert!(err.to_string().contains("access_token"));
    }

    #[test]
    fn expires_at_is_zero_when_lifetime_unknown() {
        let t = Tokens {
            access_token: "AT".into(),
            refresh_token: String::new(),
            expires_in: 0,
        };
        assert_eq!(t.expires_at(1_000), 0);
    }

    #[test]
    fn random_state_is_hex_and_varies() {
        let a = random_state();
        let b = random_state();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b, "RandomState should make collisions vanishingly rare");
    }

    // ---- token_request against a local stub, mirroring post_online ----

    async fn serve_once(listener: TcpListener, status: StatusCode, body: &'static str) -> String {
        let captured = Arc::new(Mutex::new(String::new()));
        let cap = captured.clone();
        let (stream, _) = listener.accept().await.unwrap();
        let io = TokioIo::new(stream);
        http1::Builder::new()
            .serve_connection(
                io,
                service_fn(move |req: Request<Incoming>| {
                    let cap = cap.clone();
                    async move {
                        let bytes = req.into_body().collect().await.unwrap().to_bytes();
                        *cap.lock().await = String::from_utf8_lossy(&bytes).to_string();
                        Ok::<_, std::convert::Infallible>(
                            Response::builder()
                                .status(status)
                                .body(Full::new(Bytes::from(body)))
                                .unwrap(),
                        )
                    }
                }),
            )
            .await
            .unwrap();
        let g = captured.lock().await;
        g.clone()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn token_request_parses_success_and_sends_form() {
        let listener = TcpListener::bind("localhost:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/v2/oauth2/token");
        let server = tokio::spawn(serve_once(
            listener,
            StatusCode::OK,
            r#"{"access_token":"AT","expires_in":2520,"refresh_token":"RT","token_type":"bearer"}"#,
        ));

        let form = form_encode(&[
            ("grant_type", "authorization_code"),
            ("code", "the code"),
            ("client_id", "cid"),
        ]);
        let tokens = token_request(&url, form).await.unwrap();
        assert_eq!(tokens.access_token, "AT");
        assert_eq!(tokens.refresh_token, "RT");

        let sent = server.await.unwrap();
        assert!(sent.contains("grant_type=authorization_code"));
        assert!(sent.contains("code=the%20code"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn token_request_propagates_http_error() {
        let listener = TcpListener::bind("localhost:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/v2/oauth2/token");
        let _server = tokio::spawn(serve_once(
            listener,
            StatusCode::BAD_REQUEST,
            r#"{"error":"invalid_grant"}"#,
        ));

        let err = token_request(&url, "grant_type=refresh_token".into())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("400"));
    }
}
