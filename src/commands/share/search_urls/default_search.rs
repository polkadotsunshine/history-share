//! Default-search bucket: empty name -> no prefix. Runs first so these
//! hits aren't claimed by later per-site regexes.

use super::{Site, query_site};

const TABLE: &[(&str, &str)] = &[
    (r"duckduckgo\.[^/]+", "q"),
    // `www.` anchor on Google keeps Gmail/Drive/Calendar/Docs out.
    (r"www\.google\.[^/]+", "q"),
    (r"bing\.[^/]+", "q"),
];

pub(super) fn sites() -> Vec<Site> {
    TABLE
        .iter()
        .map(|(host, param)| query_site("", host, param))
        .collect()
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
}
