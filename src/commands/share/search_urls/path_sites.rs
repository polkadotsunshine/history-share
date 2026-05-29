//! `(name, host_re, segment_alt)` table for `/segment/SLUG` searches.
//! `segment_alt` can be an alternation (`"tagged|search"`). Path
//! prefixes bake into `host_re` (e.g. Google Maps `/maps`, Pexels'
//! middle `/search/<type>`).

use super::{Site, path_site};

const TABLE: &[(&str, &str, &str)] = &[
    ("Tumblr", r"tumblr\.[^/]+", "tagged|search"),
    ("Pirate Bay", r"thepiratebay\.[^/]+", "search"),
    ("Jisho", r"jisho\.[^/]+", "search"),
    ("Pew Research", r"pewresearch\.[^/]+", "search"),
    // `/search/<type>/<slug>` -- `<type>` is the segment, `<slug>` captured.
    ("Pexels", r"pexels\.[^/]+/search", r"[^/]+"),
    // `/<type>/search/<slug>` -- `<type>` lives in host_re.
    ("Pixabay", r"pixabay\.[^/]+/[^/]+", "search"),
    // `/search/q/<slug>`.
    ("MyAbandonware", r"myabandonware\.[^/]+/search", "q"),
    ("Google Maps", r"google\.[^/]+/maps", "search|place"),
    ("AO3", r"archiveofourown\.[^/]+", "tags"),
    ("Metacritic", r"metacritic\.[^/]+", "search"),
];

pub(super) fn sites() -> Vec<Site> {
    TABLE
        .iter()
        .map(|(name, host, segment)| path_site(name, host, segment))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::commands::share::extract_searches::from_urls;

    #[test]
    fn extract_path_sites() {
        let cases: &[(&str, &str)] = &[
            (
                "https://www.tumblr.com/tagged/dragon%20warrior",
                "[Tumblr] dragon warrior",
            ),
            (
                "https://www.tumblr.com/search/rainbow%20drop",
                "[Tumblr] rainbow drop",
            ),
            (
                "https://thepiratebay.org/search/dragon%20quest%20xi",
                "[Pirate Bay] dragon quest xi",
            ),
            ("https://jisho.org/search/loto", "[Jisho] loto"),
            (
                "https://www.pewresearch.org/search/video+games",
                "[Pew Research] video games",
            ),
            ("https://www.pexels.com/search/videos/nes/", "[Pexels] nes"),
            (
                "https://pixabay.com/music/search/rpg%20battle/",
                "[Pixabay] rpg battle",
            ),
            (
                "https://www.myabandonware.com/search/q/dragon+warrior+msx",
                "[MyAbandonware] dragon warrior msx",
            ),
            (
                "https://www.google.com/maps/search/charlock+castle",
                "[Google Maps] charlock castle",
            ),
            (
                "https://www.google.com/maps/place/tantegel+castle",
                "[Google Maps] tantegel castle",
            ),
            (
                "https://archiveofourown.org/tags/Princess%20Gwaelin%20(Dragon%20Quest)",
                "[AO3] Princess Gwaelin (Dragon Quest)",
            ),
            (
                "https://www.metacritic.com/search/dragon%20quest%20xi/",
                "[Metacritic] dragon quest xi",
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
