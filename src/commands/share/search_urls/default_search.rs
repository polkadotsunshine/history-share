//! Default-search bucket: empty name -> no prefix. Runs first so these
//! hits aren't claimed by later per-site regexes.

use regex::Regex;

use super::{NameSource, Site, query_site};

// `+`->space decoder, no extra handling. DDG is built separately below so
// its bang queries can be dropped.
const TABLE: &[(&str, &str)] = &[
    // `www.` anchor on Google keeps Gmail/Drive/Calendar/Docs out.
    (r"www\.google\.[^/]+", "q"),
    (r"bing\.[^/]+", "q"),
];

pub(super) fn sites() -> Vec<Site> {
    let mut sites = vec![ddg_site()];
    sites.extend(TABLE.iter().map(|(host, param)| query_site("", host, param)));
    sites
}

/// DuckDuckGo, minus bang queries. A bang like `!g cats` or `cats !w`
/// auto-forwards to another engine, so the user never saw DDG results and
/// the destination already shows up as its own hit. The decoder returns ""
/// for those, which the extraction loop drops as an empty term.
fn ddg_site() -> Site {
    // Mirrors `query_site`'s pattern so non-bang DDG queries match as before.
    Site {
        name: NameSource::Static(""),
        pattern: Regex::new(r"duckduckgo\.[^/]+/[^#]*[?&]q=([^&#]*)").unwrap(),
        decode: |s| {
            let q = s.replace('+', " ");
            if is_bang(&q) { String::new() } else { q }
        },
    }
}

/// A DDG bang is any whitespace-delimited token starting with `!` (literal
/// or still-percent-encoded `%21`) followed by a word char — `!g`, `!yt`,
/// `!gh`. A lone `!` or trailing `wow!` is not a bang.
fn is_bang(query: &str) -> bool {
    query.split_whitespace().any(|tok| {
        tok.strip_prefix('!')
            .or_else(|| tok.strip_prefix("%21"))
            .and_then(|rest| rest.chars().next())
            .is_some_and(char::is_alphanumeric)
    })
}

#[cfg(test)]
mod tests {
    use crate::commands::share::extract_searches::from_urls;

    #[test]
    fn extract_default_searches_unprefixed() {
        let cases: &[(&str, &str)] = &[
            (
                "https://duckduckgo.com/?q=dragon+warrior+buy&ia=web",
                "dragon warrior buy",
            ),
            (
                "https://www.google.com/search?q=dragon+warrior+buy",
                "dragon warrior buy",
            ),
            (
                "https://www.bing.com/search?q=dragon%20warrior%20buy&rdr=1",
                "dragon warrior buy",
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
    fn ddg_bang_queries_are_dropped() {
        let urls: Vec<String> = [
            // Leading bang, the common case.
            "https://duckduckgo.com/?q=!g+dragon+warrior",
            // Trailing bang.
            "https://duckduckgo.com/?q=dragon+warrior+!w",
            // Percent-encoded bang.
            "https://duckduckgo.com/?q=%21yt+dragon+warrior",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert!(from_urls(&urls).is_empty(), "got {:?}", from_urls(&urls));
    }

    #[test]
    fn exclamation_in_term_is_not_a_bang() {
        // `!` not at a token start (or alone) is a real query, not a bang.
        let cases: &[(&str, &str)] = &[
            ("https://duckduckgo.com/?q=hello+world!", "hello world!"),
            ("https://duckduckgo.com/?q=wow+!", "wow !"),
        ];
        for (url, expected) in cases {
            assert_eq!(
                from_urls(&[url.to_string()]),
                vec![expected.to_string()],
                "url={url}"
            );
        }
    }
}