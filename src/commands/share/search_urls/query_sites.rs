//! `(name, host_re, param_name)` table for `?param=value` searches.
//! Anchor `host_re` to a `\.[^/]+` segment (or a specific TLD when the
//! word is generic) so unrelated hosts don't false-match.

use super::{Site, booru_query_site, query_site};

const TABLE: &[(&str, &str, &str)] = &[
    ("Google Scholar", r"scholar\.google\.[^/]+", "q"),
    // Run before wiki_search so they keep the specific label.
    ("Wikipedia", r"wikipedia\.[^/]+", "search"),
    ("Wiktionary", r"wiktionary\.[^/]+", "search"),
    ("YouTube", r"youtube\.[^/]+", "search_query"),
    ("Amazon", r"amazon\.[^/]+", "k"),
    ("MDN", r"developer\.mozilla\.[^/]+", "q"),
    ("Walmart", r"walmart\.[^/]+", "q"),
    ("Genius", r"genius\.[^/]+", "q"),
    ("OneLook", r"onelook\.[^/]+", "s"),
    ("HowLongToBeat", r"howlongtobeat\.[^/]+", "q"),
    ("IGDB", r"igdb\.[^/]+", "q"),
    ("Redbubble", r"redbubble\.[^/]+", "query"),
    ("Urban Dictionary", r"urbandictionary\.[^/]+", "term"),
    ("MobyGames", r"mobygames\.[^/]+", "q"),
    // TLD-pinned: `archive` is too generic.
    ("archive.org", r"archive\.org", "query"),
    ("KnowYourMeme", r"knowyourmeme\.[^/]+", "q"),
    ("Getty Images", r"gettyimages\.[^/]+", "phrase"),
    ("Indeed", r"indeed\.[^/]+", "q"),
    ("Firefox Addons", r"addons\.mozilla\.[^/]+", "q"),
    ("Scryfall", r"scryfall\.[^/]+", "q"),
    ("Brocoflix", r"brocoflix\.[^/]+", "query"),
    ("GOG-Games", r"gog-games\.[^/]+", "search"),
    ("CanIUse", r"caniuse\.[^/]+", "search"),
    ("SteamRip", r"steamrip\.[^/]+", "s"),
    ("Charity Navigator", r"charitynavigator\.[^/]+", "q"),
    ("FitGirl", r"fitgirl-repacks\.[^/]+", "s"),
    ("Nyaa", r"nyaa\.[^/]+", "q"),
    ("Crates.io", r"crates\.io", "q"),
    ("Godot Docs", r"docs\.godotengine\.[^/]+", "q"),
    ("1337x", r"1377x\.[^/]+", "search"),
    ("HiAnime", r"hianime\.[^/]+", "keyword"),
    ("HuggingFace", r"huggingface\.[^/]+", "search"),
    ("IMDB", r"imdb\.[^/]+", "q"),
    ("FlickyStream", r"flickystream\.[^/]+", "q"),
    ("Newgrounds", r"newgrounds\.[^/]+", "terms"),
    ("Anna's Archive", r"annas-archive\.[^/]+", "q"),
    ("PokemonDB", r"pokemondb\.[^/]+", "q"),
    ("Fiverr", r"fiverr\.[^/]+", "query"),
];

// `?tags=foo_bar`, not `?q=`: post-page `?q=` mirrors the original, and
// booru tags use `_` as the word separator.
const BOORU_TABLE: &[(&str, &str, &str)] = &[
    ("Danbooru", r"danbooru\.donmai\.us", "tags"),
    ("Safebooru", r"safebooru\.[^/]+", "tags"),
];

pub(super) fn sites() -> Vec<Site> {
    TABLE
        .iter()
        .map(|(name, host, param)| query_site(name, host, param))
        .chain(
            BOORU_TABLE
                .iter()
                .map(|(name, host, param)| booru_query_site(name, host, param)),
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::commands::share::extract_searches::from_urls;

    #[test]
    fn extract_query_sites() {
        let cases: &[(&str, &str)] = &[
            (
                "https://www.youtube.com/results?search_query=dragonlord+boss+theme",
                "[YouTube] dragonlord boss theme",
            ),
            (
                "https://www.amazon.com/s?k=erdrick+sword&ref=foo",
                "[Amazon] erdrick sword",
            ),
            (
                "https://developer.mozilla.org/en-US/search?q=stopspell",
                "[MDN] stopspell",
            ),
            (
                "https://www.walmart.com/search?q=metal+slime+plush",
                "[Walmart] metal slime plush",
            ),
            (
                "https://genius.com/search?q=dragon+warrior+theme",
                "[Genius] dragon warrior theme",
            ),
            ("https://onelook.com/thesaurus/?s=valor", "[OneLook] valor"),
            (
                "https://howlongtobeat.com/?q=dragon+warrior",
                "[HowLongToBeat] dragon warrior",
            ),
            (
                "https://www.igdb.com/search?utf8=%E2%9C%93&q=dragon+quest",
                "[IGDB] dragon quest",
            ),
            (
                "https://www.redbubble.com/shop/?query=slime+sticker",
                "[Redbubble] slime sticker",
            ),
            (
                "https://www.urbandictionary.com/define.php?term=dragon%20quest",
                "[Urban Dictionary] dragon quest",
            ),
            (
                "https://www.mobygames.com/search/?q=dragon%20warrior",
                "[MobyGames] dragon warrior",
            ),
            (
                "https://archive.org/search?query=dragon+warrior",
                "[archive.org] dragon warrior",
            ),
            (
                "https://knowyourmeme.com/search?context=&sort=&q=akira+toriyama",
                "[KnowYourMeme] akira toriyama",
            ),
            (
                "https://www.gettyimages.com/search/2/image?phrase=tantegel+castle",
                "[Getty Images] tantegel castle",
            ),
            (
                "https://www.indeed.com/jobs?q=dragon+slayer&l=Remote",
                "[Indeed] dragon slayer",
            ),
            (
                "https://addons.mozilla.org/en-US/firefox/search/?q=dragon%20quest",
                "[Firefox Addons] dragon quest",
            ),
            (
                "https://scryfall.com/search?as=grid&order=name&q=shivan+dragon",
                "[Scryfall] shivan dragon",
            ),
            (
                "https://danbooru.donmai.us/posts?tags=dragon_quest",
                "[Danbooru] dragon quest",
            ),
            (
                "https://brocoflix.xyz/pages/search?query=dq+adventure+of+dai",
                "[Brocoflix] dq adventure of dai",
            ),
            (
                "https://www.gog-games.to/?search=dragon%20quest",
                "[GOG-Games] dragon quest",
            ),
            (
                "https://scholar.google.com/scholar?hl=en&q=dragon+quest",
                "[Google Scholar] dragon quest",
            ),
            (
                "https://en.wikipedia.org/w/index.php?search=dragon+warrior&title=Special%3ASearch",
                "[Wikipedia] dragon warrior",
            ),
            (
                "https://en.wiktionary.org/w/index.php?search=wyrm&title=Special%3ASearch",
                "[Wiktionary] wyrm",
            ),
            ("https://caniuse.com/?search=scroll", "[CanIUse] scroll"),
            (
                "https://steamrip.com/?s=dragon+warrior",
                "[SteamRip] dragon warrior",
            ),
            (
                "https://www.charitynavigator.org/search?q=hauksness+rebuild",
                "[Charity Navigator] hauksness rebuild",
            ),
            (
                "https://fitgirl-repacks.site/?s=princess+gwaelin",
                "[FitGirl] princess gwaelin",
            ),
            (
                "https://nyaa.si/?f=0&c=0_0&q=dai+no+daibouken",
                "[Nyaa] dai no daibouken",
            ),
            ("https://crates.io/search?q=slime", "[Crates.io] slime"),
            (
                "https://docs.godotengine.org/en/stable/search.html?q=sprites",
                "[Godot Docs] sprites",
            ),
            (
                "https://www.1377x.to/srch?search=fairy+flute",
                "[1337x] fairy flute",
            ),
            (
                "https://hianime.to/search?keyword=dragon+quest+dai",
                "[HiAnime] dragon quest dai",
            ),
            (
                "https://huggingface.co/models?sort=downloads&search=dragon",
                "[HuggingFace] dragon",
            ),
            ("https://www.imdb.com/find/?q=Erdrick", "[IMDB] Erdrick"),
            (
                "https://flickystream.ru/search?q=Princess+Gwaelin",
                "[FlickyStream] Princess Gwaelin",
            ),
            (
                "https://www.newgrounds.com/search/summary?suitabilities=etm&terms=slime+evolution",
                "[Newgrounds] slime evolution",
            ),
            (
                "https://annas-archive.gl/search?q=strategy+guide",
                "[Anna's Archive] strategy guide",
            ),
            (
                "https://pokemondb.net/search?q=drakee",
                "[PokemonDB] drakee",
            ),
            (
                "https://www.fiverr.com/search/gigs?query=sprite+art",
                "[Fiverr] sprite art",
            ),
            (
                "https://safebooru.org/index.php?page=post&s=list&tags=princess_gwaelin",
                "[Safebooru] princess gwaelin",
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
