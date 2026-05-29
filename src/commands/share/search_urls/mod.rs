//! Search-URL recognisers. The dispatch loop walking history lives in
//! [`crate::commands::share::extract_searches`].
//!
//! Three table modules + helpers cover most sites:
//! - [`query_sites`] / [`query_site`]: `?param=value`
//! - [`path_sites`] / [`path_site`]: `/segment/SLUG`
//! - [`wiki_sites`] / [`wiki_site`]: MediaWiki `/wiki/SLUG`
//!
//! Other modules:
//! - [`default_search`][]: DDG/Google/Bing (empty name -> no prefix)
//! - [`wiki_search`]: MediaWiki search for non-Wikipedia/Wiktionary hosts
//! - [`generic`]: catch-alls for unknown sites; labels via [`NameSource::FromUrl`]

use std::borrow::Cow;
use std::sync::OnceLock;

use regex::Regex;

mod default_search;
mod generic;
mod path_sites;
mod query_sites;
mod wiki_search;
mod wiki_sites;

pub(in crate::commands::share) type Decoder = fn(&str) -> String;

/// Per-URL label for a [`Site`]. Static for named sites; computed for
/// catch-alls. `FromUrl` returning `None` aborts the match; used by
/// generic rules to honour the host blocklist without lookahead.
pub(in crate::commands::share) enum NameSource {
    Static(&'static str),
    FromUrl(fn(&str) -> Option<Cow<'static, str>>),
}

pub(in crate::commands::share) struct Site {
    /// Empty static name -> no prefix (DDG/Google/Bing pool).
    pub name: NameSource,
    pub pattern: Regex,
    pub decode: Decoder,
}

/// `?param=` search; `+` -> space decoder.
pub(super) fn query_site(name: &'static str, host_re: &str, param: &str) -> Site {
    let pattern = format!(r"{host_re}/[^#]*[?&]{param}=([^&#]*)");
    Site {
        name: NameSource::Static(name),
        pattern: Regex::new(&pattern).unwrap(),
        decode: |s| s.replace('+', " "),
    }
}

/// Booru variant of [`query_site`]: tags use `_` as the word separator.
pub(super) fn booru_query_site(name: &'static str, host_re: &str, param: &str) -> Site {
    let pattern = format!(r"{host_re}/[^#]*[?&]{param}=([^&#]*)");
    Site {
        name: NameSource::Static(name),
        pattern: Regex::new(&pattern).unwrap(),
        decode: |s| s.replace(['+', '_'], " "),
    }
}

/// `/segment/SLUG` path search; capture stops at next `/`. `segment_alt`
/// goes into a non-capturing group so alternations (`"tagged|search"`)
/// work. Path prefixes can be baked into `host_re`.
pub(super) fn path_site(name: &'static str, host_re: &str, segment_alt: &str) -> Site {
    let pattern = format!(r"{host_re}/(?:{segment_alt})/([^/?#]+)");
    Site {
        name: NameSource::Static(name),
        pattern: Regex::new(&pattern).unwrap(),
        decode: |s| s.replace('+', " "),
    }
}

/// MediaWiki `/wiki/SLUG`; `_` -> space decoder.
pub(super) fn wiki_site(name: &'static str, host_re: &str) -> Site {
    let pattern = format!(r"{host_re}/wiki/([^#?/]+)");
    Site {
        name: NameSource::Static(name),
        pattern: Regex::new(&pattern).unwrap(),
        decode: |s| s.replace('_', " "),
    }
}

pub(in crate::commands::share) fn all() -> &'static [Site] {
    static SITES: OnceLock<Vec<Site>> = OnceLock::new();
    SITES.get_or_init(build)
}

fn build() -> Vec<Site> {
    // First-match wins: default-search leads so vanilla `?q=` lands
    // unprefixed; generic trails so per-site labels stay authoritative.
    let mut sites = default_search::sites();
    sites.extend(query_sites::sites());
    sites.extend(path_sites::sites());
    sites.extend(wiki_sites::sites());
    sites.extend(wiki_search::sites());
    sites.extend(generic::sites());
    sites
}
