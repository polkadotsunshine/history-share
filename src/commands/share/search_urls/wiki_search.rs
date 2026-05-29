//! MediaWiki search detector for hosts not in [`super::wiki_sites`].
//! Two URL shapes: `/index.php?search=...` (classic) and
//! `Special:Search?query=...` (Fandom). Both label `[Wiki]`. Wikipedia
//! and Wiktionary keep their specific labels because their entries in
//! `query_sites` run first.

use regex::Regex;

use super::{NameSource, Site};

pub(super) fn sites() -> Vec<Site> {
    vec![
        Site {
            name: NameSource::Static("Wiki"),
            pattern: Regex::new(r"/index\.php[^#]*[?&]search=([^&#]*)").unwrap(),
            decode: |s| s.replace('+', " "),
        },
        Site {
            name: NameSource::Static("Wiki"),
            pattern: Regex::new(r"Special(?:%3A|:)Search[^#]*[?&]query=([^&#]*)").unwrap(),
            decode: |s| s.replace('+', " "),
        },
    ]
}

#[cfg(test)]
mod tests {
    use crate::commands::share::extract_searches::from_urls;

    #[test]
    fn extract_wiki_searches() {
        let cases: &[(&str, &str)] = &[
            (
                "https://bulbapedia.bulbagarden.net/w/index.php?title=Special%3ASearch&search=radical+red",
                "[Wiki] radical red",
            ),
            (
                "https://wiki.archlinux.org/index.php?search=keepassxc&title=Special%3ASearch",
                "[Wiki] keepassxc",
            ),
            (
                "https://en.wikisource.org/w/index.php?search=ivan+ilyitch&title=Special%3ASearch",
                "[Wiki] ivan ilyitch",
            ),
            (
                "https://ballotpedia.org/wiki/index.php?search=nyc&title=Special%3ASearch",
                "[Wiki] nyc",
            ),
            (
                "https://dragonquest.fandom.com/wiki/Special:Search?query=poison&scope=internal",
                "[Wiki] poison",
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
    fn article_reads_dont_match() {
        let urls = vec![
            "https://amphibia.fandom.com/wiki/Sasha_Waybright".to_string(),
            "https://fearandhunger.wiki.gg/wiki/Girl".to_string(),
            "https://bulbapedia.bulbagarden.net/wiki/Meowth_(Team_Rocket)".to_string(),
            "https://zeldawiki.wiki/wiki/Fairy_Fountain".to_string(),
        ];
        assert!(from_urls(&urls).is_empty(), "got {:?}", from_urls(&urls));
    }

    #[test]
    fn wikipedia_search_keeps_specific_prefix() {
        let urls = vec![
            "https://en.wikipedia.org/w/index.php?title=Special:Search&fulltext=1&search=dragon+warrior&ns0=1"
                .to_string(),
        ];
        assert_eq!(
            from_urls(&urls),
            vec!["[Wikipedia] dragon warrior".to_string()]
        );
    }
}
