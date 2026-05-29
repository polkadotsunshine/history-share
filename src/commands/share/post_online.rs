//! Tumblr NPF POST via hyper + hyper-tls. Errors surface as `io::Error`
//! shaped `http <code> <reason>` so [`crate::cli::error::from_tumblr`] can
//! parse the status.

use std::io;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_tls::HttpsConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;

use crate::cli::json;
use crate::cli::output::Output;

pub(super) fn send(
    token: &str,
    blog: &str,
    searches: &[String],
    default_tags: &[String],
    state: &str,
    publish_on: Option<&str>,
    out: &Output,
) -> io::Result<()> {
    if token.is_empty() {
        return Err(io::Error::other("tumblr_key is empty"));
    }
    if blog.is_empty() {
        return Err(io::Error::other("tumblr_blog is empty"));
    }
    let url = format!("https://api.tumblr.com/v2/blog/{blog}/posts");
    let body = build_post_body(searches, default_tags, state, publish_on);
    out.verbose(format!("POST {url}"));
    out.debug(format!("body: {body}"));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(io::Error::other)?;
    rt.block_on(post_request(&url, token, body))
}

/// Tumblr's cap; over 30 tags -> 400.
const TUMBLR_TAG_LIMIT: usize = 30;

/// Attribution text prefixed to every post; the `PROJECT_URL` tail is turned
/// into a real link via an NPF inline `link` formatting range.
const ATTRIBUTION_PREFIX: &str = "My recent search history. Generated with ";
const PROJECT_URL: &str = "https://github.com/polkadotsunshine/history-share";

/// Insert a "keep reading" break after this many search entries...
const READ_MORE_AFTER: usize = 5;
/// ...but only once a post has more than this many entries.
const READ_MORE_THRESHOLD: usize = 9;

/// Build a Tumblr NPF body:
///   - block 0: an attribution paragraph linking [`PROJECT_URL`];
///   - blocks 1..=N: each search as a list-item text block, so Tumblr
///     renders a numbered list.
///
/// When there are more than [`READ_MORE_THRESHOLD`] searches, a `rows`
/// layout with `truncate_after` inserts a "keep reading" break after the
/// attribution + first [`READ_MORE_AFTER`] entries. In that case the entries
/// *above* the break use `unordered-list-item` (bullets): Tumblr renders the
/// two halves as separate lists, so a numbered top half would restart the
/// count below the break and show two sets of numbers in a row.
///
/// `tags` carries only the caller-supplied `default_tags` (config tags +
/// `--tag` extras, joined upstream): trimmed, case-insensitively deduped,
/// and capped at [`TUMBLR_TAG_LIMIT`]. Searches never become tags.
fn build_post_body(
    searches: &[String],
    default_tags: &[String],
    state: &str,
    publish_on: Option<&str>,
) -> String {
    let split_list = searches.len() > READ_MORE_THRESHOLD;
    let mut content: Vec<String> = Vec::with_capacity(searches.len() + 1);
    content.push(attribution_block());
    content.extend(searches.iter().enumerate().map(|(i, s)| {
        // Above-the-break entries become bullets when the list is split; see
        // the doc comment. Otherwise everything is a numbered list item.
        let subtype = if split_list && i < READ_MORE_AFTER {
            "unordered-list-item"
        } else {
            "ordered-list-item"
        };
        format!(
            r#"{{"type":"text","subtype":"{subtype}","text":{}}}"#,
            json::string(s)
        )
    }));

    // Tumblr's NPF create endpoint takes `tags` as a single comma-separated
    // string, NOT a JSON array -- sending an array is a 400. (Confirmed in
    // tumblr/docs: "tags | String | A comma-separated list of tags".)
    let tags = clean_tags(default_tags);
    let mut body = format!(r#"{{"content":[{}]"#, content.join(","));
    if let Some(layout) = read_more_layout(searches.len(), content.len()) {
        body.push_str(&format!(r#","layout":{layout}"#));
    }
    body.push_str(&format!(
        r#","tags":{},"state":{}"#,
        json::string(&tags.join(",")),
        json::string(state),
    ));
    if let Some(when) = publish_on {
        body.push_str(&format!(r#","publish_on":{}"#, json::string(when)));
    }
    body.push('}');
    body
}

/// The attribution paragraph (NPF block 0), with an inline `link` range
/// covering the trailing URL. NPF formatting indices count Unicode code
/// points, which `chars().count()` matches.
fn attribution_block() -> String {
    let text = format!("{ATTRIBUTION_PREFIX}{PROJECT_URL}");
    let start = ATTRIBUTION_PREFIX.chars().count();
    let end = text.chars().count();
    format!(
        r#"{{"type":"text","text":{},"formatting":[{{"start":{},"end":{},"type":"link","url":{}}}]}}"#,
        json::string(&text),
        start,
        end,
        json::string(PROJECT_URL),
    )
}

/// A `rows` layout that truncates after the attribution + first
/// [`READ_MORE_AFTER`] entries, or `None` when the post is short enough that
/// no "keep reading" break is wanted. `total_blocks` includes block 0.
fn read_more_layout(num_entries: usize, total_blocks: usize) -> Option<String> {
    if num_entries <= READ_MORE_THRESHOLD {
        return None;
    }
    // Each block gets its own row so `truncate_after` can fall cleanly
    // between entries (Tumblr forbids a break that splits a single row).
    let rows: Vec<String> = (0..total_blocks)
        .map(|i| format!(r#"{{"blocks":[{i}]}}"#))
        .collect();
    // `truncate_after` is the index of the last visible block. Block 0 is
    // the attribution and entry k sits at block index k, so the 5th entry is
    // block index READ_MORE_AFTER -- everything after it goes under the break.
    Some(format!(
        r#"[{{"type":"rows","display":[{}],"truncate_after":{}}}]"#,
        rows.join(","),
        READ_MORE_AFTER,
    ))
}

fn clean_tags(tags: &[String]) -> Vec<String> {
    use std::collections::HashSet;
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let trimmed = t.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_lowercase()) {
            out.push(trimmed.to_string());
            if out.len() >= TUMBLR_TAG_LIMIT {
                break;
            }
        }
    }
    out
}

async fn post_request(url: &str, token: &str, body: String) -> io::Result<()> {
    let https = HttpsConnector::new();
    let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new()).build(https);

    let req = Request::builder()
        .method(Method::POST)
        .uri(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .header(
            "User-Agent",
            concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")),
        )
        .body(Full::new(Bytes::from(body)))
        .map_err(io::Error::other)?;

    let res = client.request(req).await.map_err(io::Error::other)?;
    let status = res.status();
    let body_bytes = res
        .into_body()
        .collect()
        .await
        .map_err(io::Error::other)?
        .to_bytes();

    if !status.is_success() {
        // `http <code> <reason>`; see crate::cli::error::from_tumblr, which
        // parses the status off the front. We append Tumblr's own error
        // `detail`/`title` (e.g. "Limit Exceeded", bad-field messages) since
        // an opaque 400 is otherwise undebuggable. Only those structured
        // fields are surfaced -- not the raw body, which can echo the posted
        // search text back.
        let mut msg = format!(
            "http {} {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or(""),
        );
        if let Some(detail) = tumblr_error_detail(&String::from_utf8_lossy(&body_bytes)) {
            msg.push_str(": ");
            msg.push_str(&detail);
        }
        return Err(io::Error::other(msg));
    }
    let _ = body_bytes;
    Ok(())
}

/// Pull the human-readable reason out of a Tumblr error envelope
/// (`{"meta":...,"errors":[{"title":"...","detail":"..."}]}`). Prefers
/// `detail`, falls back to `title`. Hand-rolled to avoid a JSON dep; good
/// enough for the small, well-shaped error objects Tumblr returns.
fn tumblr_error_detail(body: &str) -> Option<String> {
    json_string_field(body, "detail").or_else(|| json_string_field(body, "title"))
}

/// First string value for `"key"` in a flat JSON fragment, with the common
/// escapes unescaped. Returns `None` if absent or empty.
fn json_string_field(body: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let at = body.find(&needle)? + needle.len();
    let after_colon = body[at..].find(':')? + at + 1;
    let rest = body[after_colon..].trim_start();
    let mut chars = rest.strip_prefix('"')?.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return (!out.is_empty()).then_some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::output::ColorMode;

    use hyper::body::Incoming;
    use hyper::server::conn::http1;
    use hyper::service::service_fn;
    use hyper::{Response, StatusCode};
    use hyper_util::rt::TokioIo;
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    #[test]
    fn build_post_body_shape() {
        let body = build_post_body(
            &["erdrick".into(), "gwaelin".into()],
            &["history-share".into()],
            "published",
            None,
        );
        assert!(body.contains(r#""type":"text""#));
        assert!(body.contains(r#""text":"erdrick""#));
        assert!(body.contains(r#""text":"gwaelin""#));
        // Tumblr wants tags as a comma-separated string, not a JSON array.
        assert!(body.contains(r#""tags":"history-share""#));
        assert!(body.contains(r#""state":"published""#));
        assert!(!body.contains("publish_on"));
    }

    #[test]
    fn build_post_body_includes_state() {
        let body = build_post_body(&["slime".into()], &[], "draft", None);
        assert!(body.contains(r#""state":"draft""#));
        assert!(!body.contains("publish_on"));
    }

    #[test]
    fn searches_are_never_tags() {
        let body = build_post_body(
            &["erdrick".into(), "gwaelin".into()],
            &[],
            "published",
            None,
        );
        // Searches go into content blocks, not tags. No tags -> empty string.
        assert!(body.contains(r#""text":"erdrick""#));
        assert!(body.contains(r#""tags":"""#));
    }

    /// Pull the comma-separated `tags` string value out of a built body.
    fn tags_value(body: &str) -> Vec<String> {
        let key = r#""tags":""#;
        let start = body.find(key).expect("tags field present") + key.len();
        let end = start + body[start..].find('"').expect("tags string terminator");
        let raw = &body[start..end];
        if raw.is_empty() {
            Vec::new()
        } else {
            raw.split(',').map(str::to_string).collect()
        }
    }

    #[test]
    fn build_post_body_caps_tags_at_tumblr_limit() {
        let defaults: Vec<String> = (0..35).map(|i| format!("tag {i}")).collect();
        let body = build_post_body(&["slime".into()], &defaults, "published", None);
        let tags = tags_value(&body);

        assert_eq!(tags.len(), TUMBLR_TAG_LIMIT);
        assert!(tags.contains(&format!("tag {}", TUMBLR_TAG_LIMIT - 1)));
        assert!(
            !tags.contains(&format!("tag {TUMBLR_TAG_LIMIT}")),
            "tags should not include tag {TUMBLR_TAG_LIMIT}: {tags:?}"
        );
    }

    #[test]
    fn build_post_body_does_not_truncate_below_limit() {
        let defaults: Vec<String> = (0..5).map(|i| format!("tag {i}")).collect();
        let body = build_post_body(&["slime".into()], &defaults, "published", None);
        let tags = tags_value(&body);
        for i in 0..5 {
            assert!(tags.contains(&format!("tag {i}")));
        }
    }

    #[test]
    fn body_opens_with_attribution_block_linking_the_repo() {
        let body = build_post_body(&["slime".into()], &[], "draft", None);
        let expected_text = format!("{ATTRIBUTION_PREFIX}{PROJECT_URL}");
        assert!(body.contains(&expected_text));
        assert!(body.contains(&format!(r#""type":"link","url":"{PROJECT_URL}""#)));
        // The link range covers exactly the trailing URL.
        let start = ATTRIBUTION_PREFIX.chars().count();
        let end = start + PROJECT_URL.chars().count();
        assert!(body.contains(&format!(r#""start":{start},"end":{end},"type":"link""#)));
        // Attribution is the first block, before any list item.
        let attr = body.find(ATTRIBUTION_PREFIX).unwrap();
        let first_item = body.find("list-item").unwrap();
        assert!(attr < first_item);
    }

    #[test]
    fn short_lists_are_fully_ordered() {
        let body = build_post_body(&["erdrick".into(), "gwaelin".into()], &[], "draft", None);
        assert_eq!(body.matches(r#""subtype":"ordered-list-item""#).count(), 2);
        // No split -> no bullets, a single numbered list.
        assert!(!body.contains("unordered-list-item"));
        assert!(body.contains(r#"{"type":"text","subtype":"ordered-list-item","text":"erdrick"}"#));
        assert!(body.contains(r#"{"type":"text","subtype":"ordered-list-item","text":"gwaelin"}"#));
    }

    #[test]
    fn no_read_more_at_or_below_nine_entries() {
        let nine: Vec<String> = (0..9).map(|i| format!("q{i}")).collect();
        let body = build_post_body(&nine, &[], "draft", None);
        assert!(
            !body.contains("layout"),
            "9 entries should not truncate: {body}"
        );
        assert!(!body.contains("truncate_after"));
        // No split -> still a single numbered list, no bullets.
        assert!(!body.contains("unordered-list-item"));
    }

    #[test]
    fn read_more_breaks_after_five_entries_above_nine() {
        let ten: Vec<String> = (0..10).map(|i| format!("q{i}")).collect();
        let body = build_post_body(&ten, &[], "draft", None);
        assert!(body.contains(r#""type":"rows""#));
        // Block 0 is the attribution; the 5th entry is block index 5.
        assert!(body.contains(r#""truncate_after":5"#));
        // Every block (attribution + 10 entries = 11) is present in the rows.
        assert!(body.contains(r#"{"blocks":[0]}"#));
        assert!(body.contains(r#"{"blocks":[10]}"#));
    }

    #[test]
    fn split_list_uses_bullets_above_break_and_numbers_below() {
        let ten: Vec<String> = (0..10).map(|i| format!("q{i}")).collect();
        let body = build_post_body(&ten, &[], "draft", None);
        // First READ_MORE_AFTER entries are bullets; the rest stay numbered.
        // Two restarting numbered lists would show "1..5" then "1..5" again,
        // so the visible top half is unordered.
        assert_eq!(
            body.matches(r#""subtype":"unordered-list-item""#).count(),
            5
        );
        assert_eq!(body.matches(r#""subtype":"ordered-list-item""#).count(), 5);
        // Boundary: 5th entry (index 4) is a bullet, 6th (index 5) numbered.
        assert!(body.contains(r#""subtype":"unordered-list-item","text":"q4""#));
        assert!(body.contains(r#""subtype":"ordered-list-item","text":"q5""#));
    }

    #[test]
    fn build_post_body_includes_publish_on_when_set() {
        let body = build_post_body(
            &["slime".into()],
            &[],
            "queue",
            Some("2026-06-01T12:00:00Z"),
        );
        assert!(body.contains(r#""state":"queue""#));
        assert!(body.contains(r#""publish_on":"2026-06-01T12:00:00Z""#));
    }

    #[test]
    fn default_tags_dedupe_case_insensitively() {
        let body = build_post_body(
            &["erdrick".into()],
            &[
                "history-share".into(),
                "HISTORY-SHARE".into(),
                "original".into(),
            ],
            "published",
            None,
        );
        // Preserves first-seen casing; duplicate ignored. Comma-joined string.
        assert!(body.contains(r#""tags":"history-share,original""#));
    }

    #[test]
    fn tumblr_error_detail_prefers_detail_then_title() {
        let body = r#"{"meta":{"status":400,"msg":"Bad Request"},"errors":[{"title":"Bad Request","detail":"Limit Exceeded"}]}"#;
        assert_eq!(tumblr_error_detail(body).as_deref(), Some("Limit Exceeded"));

        let title_only = r#"{"errors":[{"title":"Not Authorized"}]}"#;
        assert_eq!(
            tumblr_error_detail(title_only).as_deref(),
            Some("Not Authorized")
        );
    }

    #[test]
    fn tumblr_error_detail_absent_yields_none() {
        assert!(tumblr_error_detail(r#"{"meta":{"status":500}}"#).is_none());
        assert!(tumblr_error_detail("not json at all").is_none());
        // Present but empty -> treated as no detail.
        assert!(tumblr_error_detail(r#"{"detail":""}"#).is_none());
    }

    #[derive(Default, Clone)]
    struct Captured {
        method: String,
        path: String,
        auth: String,
        content_type: String,
        body: String,
    }

    async fn run_capture_server(listener: TcpListener, status: StatusCode) -> Captured {
        let captured = Arc::new(Mutex::new(Captured::default()));
        let cap = captured.clone();
        let (stream, _) = listener.accept().await.unwrap();
        let io = TokioIo::new(stream);
        http1::Builder::new()
            .serve_connection(
                io,
                service_fn(move |req: Request<Incoming>| {
                    let cap = cap.clone();
                    async move {
                        let method = req.method().to_string();
                        let path = req.uri().path().to_string();
                        let auth = req
                            .headers()
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let content_type = req
                            .headers()
                            .get("content-type")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let body = req.into_body().collect().await.unwrap().to_bytes();
                        let body = String::from_utf8_lossy(&body).to_string();
                        *cap.lock().await = Captured {
                            method,
                            path,
                            auth,
                            content_type,
                            body,
                        };
                        Ok::<_, std::convert::Infallible>(
                            Response::builder()
                                .status(status)
                                .body(Full::new(Bytes::from("{}")))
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
    async fn post_request_sends_expected_payload() {
        let listener = TcpListener::bind("localhost:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/v2/blog/tantegel.tumblr.com/posts");

        let server = tokio::spawn(run_capture_server(listener, StatusCode::CREATED));

        let body = build_post_body(
            &["erdrick".into(), "gwaelin".into()],
            &["history-share".into()],
            "published",
            None,
        );
        post_request(&url, "ERDRICKS_TOKEN", body).await.unwrap();

        let c = server.await.unwrap();
        assert_eq!(c.method, "POST");
        assert_eq!(c.path, "/v2/blog/tantegel.tumblr.com/posts");
        assert_eq!(c.auth, "Bearer ERDRICKS_TOKEN");
        assert_eq!(c.content_type, "application/json");
        assert!(c.body.contains(r#""text":"erdrick""#));
        assert!(c.body.contains(r#""tags":"history-share""#));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn post_request_propagates_http_error() {
        let listener = TcpListener::bind("localhost:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/v2/blog/charlock/posts");

        let _server = tokio::spawn(run_capture_server(listener, StatusCode::UNAUTHORIZED));

        let err = post_request(&url, "ROTTEN_KEY", "{}".into())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("401"));
    }

    #[test]
    fn empty_token_errors() {
        let out = Output::new(-1, ColorMode::Never, false);
        let err = send(
            "",
            "tantegel",
            &["slime".into()],
            &[],
            "published",
            None,
            &out,
        )
        .unwrap_err();
        assert!(err.to_string().contains("tumblr_key"));
    }

    #[test]
    fn empty_blog_errors() {
        let out = Output::new(-1, ColorMode::Never, false);
        let err = send(
            "magic_key",
            "",
            &["slime".into()],
            &[],
            "published",
            None,
            &out,
        )
        .unwrap_err();
        assert!(err.to_string().contains("tumblr_blog"));
    }
}
