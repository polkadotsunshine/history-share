//! Catch-all rules for sites we haven't named. Labels derive from the
//! URL host. Runs last so per-site labels win.
//!
//! `s` and `p` are excluded from the param allowlist (overwhelmingly
//! pagination/share-source on hosts where they appear).
//!
//! Hosts in [`BLOCKLIST_HOSTS`] are skipped by all generic rules so
//! Jira/Datadog/Notion/Figma filter-strings don't get tagged.

use std::borrow::Cow;

use regex::Regex;

use super::{NameSource, Site};

/// Suffix-matched against the URL host. Each entry blocks `host == X`
/// and `host ends_with .X`.
const BLOCKLIST_HOSTS: &[&str] = &[
    // Internal Jira ticket keys (`?q=`) and Confluence searches.
    "atlassian.net",
    // Datadog monitor/log/dashboard queries.
    "datadoghq.com",
    // Library research filter strings.
    "ebsco.com",
    // PR/issue filter strings and GitHub-internal navigation.
    "github.com",
    "notion.so",
    "figma.com",
    "temporal.io",
    "slack.com",
    "linear.app",
    // Google personal/work subdomains: Gmail, Drive, Calendar, Docs,
    // Sites, Meet. The `?q=` on these is private workspace search.
    "mail.google.com",
    "drive.google.com",
    "calendar.google.com",
    "docs.google.com",
    "sites.google.com",
    "meet.google.com",
];

pub(super) fn sites() -> Vec<Site> {
    let plus_decoder: super::Decoder = |s| s.replace('+', " ");
    vec![
        Site {
            name: NameSource::FromUrl(host_label),
            pattern: Regex::new(
                r"/(?:search|find|results|lookup)(?:/[^?#]*)?\?(?:[^#&]*&)*(?:q|query|term|keyword|phrase|text)=([^&#]*)",
            )
            .unwrap(),
            decode: plus_decoder,
        },
        Site {
            name: NameSource::FromUrl(host_label_strip_search_subdomain),
            pattern: Regex::new(
                r"://search\.[^/]+/[^#]*[?&](?:q|query|term|keyword)=([^&#]*)",
            )
            .unwrap(),
            decode: plus_decoder,
        },
        Site {
            name: NameSource::FromUrl(host_label),
            pattern: Regex::new(
                r"/(?:tags|tagged|topic|topics|category|categories)/([^/?#]+)",
            )
            .unwrap(),
            decode: plus_decoder,
        },
        Site {
            name: NameSource::FromUrl(host_label_strip_wiki_subdomain),
            pattern: Regex::new(r"://wiki\.[^/]+/[^#]*[?&]search=([^&#]*)").unwrap(),
            decode: plus_decoder,
        },
        Site {
            name: NameSource::FromUrl(host_label_when_search_in_host),
            pattern: Regex::new(
                r"://[^/]*search[^/]*/[^#]*[?&](?:q|query|term|keyword)=([^&#]*)",
            )
            .unwrap(),
            decode: plus_decoder,
        },
    ]
}

fn host_of(url: &str) -> Option<&str> {
    let after_scheme = url.split_once("://")?.1;
    let end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let host = &after_scheme[..end];
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    (!host.is_empty()).then_some(host)
}

fn is_blocklisted(host: &str) -> bool {
    BLOCKLIST_HOSTS
        .iter()
        .any(|b| host == *b || host.ends_with(&format!(".{b}")))
}

fn label_from_host(host: &str, strip_prefix: &str) -> Option<Cow<'static, str>> {
    if is_blocklisted(host) {
        return None;
    }
    let trimmed = host.strip_prefix(strip_prefix).unwrap_or(host);
    let trimmed = trimmed.strip_prefix("www.").unwrap_or(trimmed);
    (!trimmed.is_empty()).then(|| Cow::Owned(trimmed.to_string()))
}

fn host_label(url: &str) -> Option<Cow<'static, str>> {
    label_from_host(host_of(url)?, "")
}

fn host_label_strip_search_subdomain(url: &str) -> Option<Cow<'static, str>> {
    label_from_host(host_of(url)?, "search.")
}

fn host_label_strip_wiki_subdomain(url: &str) -> Option<Cow<'static, str>> {
    label_from_host(host_of(url)?, "wiki.")
}

fn host_label_when_search_in_host(url: &str) -> Option<Cow<'static, str>> {
    let host = host_of(url)?;
    if !host.contains("search") {
        return None;
    }
    label_from_host(host, "")
}

#[cfg(test)]
mod tests {
    use crate::commands::share::extract_searches::from_urls;

    #[test]
    fn search_find_paths_with_canonical_params() {
        let cases: &[(&str, &str)] = &[
            ("https://example.com/search?q=foo", "[example.com] foo"),
            ("https://example.com/find/?q=bar", "[example.com] bar"),
            ("https://example.com/lookup?term=baz", "[example.com] baz"),
            (
                "https://example.com/search/?utf8=ok&query=multi+word",
                "[example.com] multi word",
            ),
            // `www.` stripped.
            ("https://www.example.com/search?q=hi", "[example.com] hi"),
        ];
        for (url, expected) in cases {
            assert_eq!(
                from_urls(&[url.to_string()]),
                vec![expected.to_string()],
                "url={url}"
            );
        }
    }

    #[test]
    fn rejects_non_search_paths_and_pagination_params() {
        let urls: Vec<String> = [
            // Path looks like `search` but isn't a segment.
            "https://example.com/research?q=foo",
            "https://example.com/searchable?q=foo",
            // Path segment ok but param is pagination/share, not search.
            "https://example.com/search?p=2",
            "https://example.com/search?s=20",
            // No /search path.
            "https://example.com/?q=foo",
        ]
        .iter()
        .map(|u| u.to_string())
        .collect();
        assert!(from_urls(&urls).is_empty(), "got {:?}", from_urls(&urls));
    }

    #[test]
    fn search_subdomain() {
        let urls = vec!["https://search.example.com/?q=widgets".to_string()];
        assert_eq!(from_urls(&urls), vec!["[example.com] widgets".to_string()]);
    }

    #[test]
    fn tag_paths() {
        let cases: &[(&str, &str)] = &[
            ("https://example.com/tags/awesome", "[example.com] awesome"),
            (
                "https://example.com/tagged/cool+stuff",
                "[example.com] cool stuff",
            ),
            (
                "https://example.com/category/general",
                "[example.com] general",
            ),
        ];
        for (url, expected) in cases {
            assert_eq!(
                from_urls(&[url.to_string()]),
                vec![expected.to_string()],
                "url={url}"
            );
        }
    }

    #[test]
    fn wiki_subdomain_with_search() {
        let urls = vec!["https://wiki.example.com/?search=foo".to_string()];
        assert_eq!(from_urls(&urls), vec!["[example.com] foo".to_string()]);
    }

    #[test]
    fn host_contains_search() {
        // No `/search` path so G1 misses, but the host carries the signal.
        let urls = vec!["https://mysearchsite.com/?q=papers".to_string()];
        assert_eq!(
            from_urls(&urls),
            vec!["[mysearchsite.com] papers".to_string()]
        );
    }

    #[test]
    fn blocklisted_hosts_skip_generic_rules() {
        let urls: Vec<String> = [
            "https://tantagel.atlassian.net/jira/search?q=foo",
            "https://app.datadoghq.com/monitors?q=queue",
            "https://github.com/search?q=is:open",
            "https://www.notion.so/search?q=meeting",
            "https://drive.google.com/drive/u/0/search?q=ppn",
            // Tag-path on a blocked host.
            "https://example.atlassian.net/tags/blocker",
        ]
        .iter()
        .map(|u| u.to_string())
        .collect();
        assert!(from_urls(&urls).is_empty(), "got {:?}", from_urls(&urls));
    }

    #[test]
    fn named_sites_win_before_generic() {
        // Crates.io has a dedicated entry in `query_sites`; generic G1
        // must not overwrite the `[Crates.io]` label.
        let urls = vec!["https://crates.io/search?q=regex".to_string()];
        assert_eq!(from_urls(&urls), vec!["[Crates.io] regex".to_string()]);
    }
}
