//! `/wiki/SLUG` article reads. Wikipedia and Wiktionary only; for
//! those two, viewing an article counts as searching for it. Other
//! wikis only register via [`super::wiki_search`] on real search URLs.

use super::{Site, wiki_site};

const TABLE: &[(&str, &str)] = &[
    ("Wikipedia", r"wikipedia\.[^/]+"),
    ("Wiktionary", r"wiktionary\.[^/]+"),
];

pub(super) fn sites() -> Vec<Site> {
    TABLE
        .iter()
        .map(|(name, host)| wiki_site(name, host))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::commands::share::extract_searches::from_urls;

    #[test]
    fn extract_wiki_sites() {
        let cases: &[(&str, &str)] = &[
            (
                "https://en.wikipedia.org/wiki/Dragon_Quest_(video_game)",
                "[Wikipedia] Dragon Quest (video game)",
            ),
            ("https://en.wiktionary.org/wiki/sword", "[Wiktionary] sword"),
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
    fn other_wikis_article_reads_are_skipped() {
        let urls = vec![
            "https://amphibia.fandom.com/wiki/Sasha_Waybright".to_string(),
            "https://fearandhunger.wiki.gg/wiki/Girl".to_string(),
            "https://bulbapedia.bulbagarden.net/wiki/Meowth_(Team_Rocket)".to_string(),
            "https://zeldawiki.wiki/wiki/Fairy_Fountain".to_string(),
        ];
        assert!(from_urls(&urls).is_empty(), "got {:?}", from_urls(&urls));
    }
}
