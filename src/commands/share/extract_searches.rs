//! URL -> search-term extraction. Sites live in [`super::search_urls`];
//! `dedupe` is case-insensitive, first-seen-wins.

use std::collections::HashSet;

use super::search_urls;

#[cfg(test)]
pub(super) fn from_urls(urls: &[String]) -> Vec<String> {
    from_urls_traced(urls, |_, _| {})
}

/// Walk `urls`, calling `trace(label, term)` per match. Used by `-d`.
pub(super) fn from_urls_traced(urls: &[String], mut trace: impl FnMut(&str, &str)) -> Vec<String> {
    use std::borrow::Cow;
    let mut out = Vec::new();
    for url in urls {
        for site in search_urls::all() {
            let Some(caps) = site.pattern.captures(url) else {
                continue;
            };
            // FromUrl->None = generic rule abstaining (blocklist); fall through.
            let name: Cow<'static, str> = match &site.name {
                search_urls::NameSource::Static(s) => Cow::Borrowed(*s),
                search_urls::NameSource::FromUrl(f) => match f(url) {
                    Some(n) => n,
                    None => continue,
                },
            };
            let raw = (site.decode)(&caps[1]);
            let cleaned = percent_decode(&raw).trim().to_string();
            if !cleaned.is_empty() {
                trace(name.as_ref(), &cleaned);
                if name.is_empty() {
                    out.push(cleaned);
                } else {
                    out.push(format!("[{name}] {cleaned}"));
                }
            }
            break;
        }
    }
    out
}

pub(super) fn dedupe(v: &mut Vec<String>) {
    let mut seen: HashSet<String> = HashSet::new();
    v.retain(|s| seen.insert(s.to_lowercase()));
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // %XX -> byte; malformed escapes fall through as literal `%`.
        let decoded = if bytes[i] == b'%' && i + 2 < bytes.len() {
            std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        } else {
            None
        };
        if let Some(byte) = decoded {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_basic() {
        assert_eq!(percent_decode("tantegel%20castle"), "tantegel castle");
        // Multi-byte UTF-8 escape.
        assert_eq!(percent_decode("caf%C3%A9"), "café");
        assert_eq!(percent_decode("erdrick"), "erdrick");
    }

    #[test]
    fn dedupe_case_insensitive() {
        let mut v = vec![
            "Erdrick".into(),
            "erdrick".into(),
            "Slime".into(),
            "Erdrick".into(),
        ];
        dedupe(&mut v);
        assert_eq!(v, vec!["Erdrick".to_string(), "Slime".to_string()]);
    }

    #[test]
    fn extract_skips_unrelated() {
        let urls = vec!["https://nesmaps.com/maps/DragonWarrior/DragonWarriorMaps.html".into()];
        assert!(from_urls(&urls).is_empty());
    }

    #[test]
    fn percent_decode_handles_trailing_percent() {
        assert_eq!(percent_decode("erdrick%"), "erdrick%");
        assert_eq!(percent_decode("erdrick%2"), "erdrick%2");
    }

    #[test]
    fn percent_decode_handles_invalid_hex() {
        assert_eq!(percent_decode("foo%ZZbar"), "foo%ZZbar");
        assert_eq!(percent_decode("foo%20%ZZbar"), "foo %ZZbar");
    }

    #[test]
    fn from_urls_traced_reports_site_and_term() {
        let urls = vec![
            "https://duckduckgo.com/?q=erdrick".into(),
            "https://en.wikipedia.org/wiki/Dragon_Quest_(video_game)".into(),
        ];
        let mut seen: Vec<(String, String)> = Vec::new();
        let _ = from_urls_traced(&urls, |site, term| {
            seen.push((site.to_string(), term.to_string()));
        });
        assert_eq!(
            seen,
            vec![
                ("".to_string(), "erdrick".to_string()),
                (
                    "Wikipedia".to_string(),
                    "Dragon Quest (video game)".to_string()
                ),
            ]
        );
    }

    #[test]
    fn from_urls_traced_skips_empty_terms() {
        let urls = vec!["https://duckduckgo.com/?q=".into()];
        let mut count = 0;
        let _ = from_urls_traced(&urls, |_, _| count += 1);
        assert_eq!(count, 0);
    }

    #[test]
    fn dedupe_preserves_first_seen_order() {
        let mut v = vec!["a".into(), "b".into(), "A".into(), "c".into(), "B".into()];
        dedupe(&mut v);
        assert_eq!(v, vec!["a".to_string(), "b".to_string(), "c".to_string()]);
    }
}
