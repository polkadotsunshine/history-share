//! Substring redaction. Matches go through two passes:
//! 1. case-insensitive substring (covers multi-word entries like "jane doe");
//! 2. per-word Damerau-Levenshtein for single-word entries above
//!    [`MIN_FUZZY_LEN`], gated by [`FUZZY_SIMILARITY_THRESHOLD`].
//!
//! Three guards keep fuzzy matching tight:
//! - [`MIN_FUZZY_LEN`] (5). At the 0.75 floor, len <= 4 can't tolerate
//!   any edit anyway.
//! - [`MAX_FUZZY_EDITS`] (3). Absolute cap; without it a 28-char term
//!   tolerates 4 edits, which crosses into matching unrelated words.
//! - First character (case-folded) must match. Initial-letter typos are
//!   rare; the gate kills false positives like `erdrick` vs `orderick`.
//!
//! Matches collect as byte spans, merge, then emit in one pass so the
//! `[REDACTED]` placeholder isn't re-scanned by later terms.

use std::sync::OnceLock;

use regex::{Regex, RegexBuilder};
use strsim::damerau_levenshtein;

pub(super) const REDACTED: &str = "[REDACTED]";

const FUZZY_SIMILARITY_THRESHOLD: f64 = 0.75;
const MIN_FUZZY_LEN: usize = 5;
const MAX_FUZZY_EDITS: usize = 3;

fn word_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\b\w+\b").unwrap())
}

/// Precompiled redact state. Build once per redact-list snapshot;
/// the prompt re-renders after each edit and shares the same instance.
pub(super) struct Redactor {
    /// One regex per term (not a single alternation) so overlapping
    /// terms each contribute spans; `apply_spans` unions them.
    literal: Vec<Regex>,
    /// Single-word terms >= [`MIN_FUZZY_LEN`], pre-lowered with char
    /// count and first-char cached.
    fuzzy_terms: Vec<FuzzyTerm>,
}

struct FuzzyTerm {
    lowered: String,
    chars: usize,
    first: char,
}

impl Redactor {
    pub(super) fn new(terms: &[String]) -> Self {
        let mut literal: Vec<Regex> = Vec::with_capacity(terms.len());
        let mut fuzzy_terms: Vec<FuzzyTerm> = Vec::new();
        for p in terms {
            let p = p.trim();
            if p.is_empty() {
                continue;
            }
            if let Ok(re) = RegexBuilder::new(&regex::escape(p))
                .case_insensitive(true)
                .build()
            {
                literal.push(re);
            }
            // Multi-word terms rely on the substring pass; fuzzy is per-word.
            let is_single_word = !p.chars().any(char::is_whitespace);
            let term_chars = p.chars().count();
            if is_single_word && term_chars >= MIN_FUZZY_LEN {
                let lowered = p.to_lowercase();
                if let Some(first) = lowered.chars().next() {
                    fuzzy_terms.push(FuzzyTerm {
                        lowered,
                        chars: term_chars,
                        first,
                    });
                }
            }
        }
        Self {
            literal,
            fuzzy_terms,
        }
    }

    pub(super) fn apply(&self, search: &str) -> String {
        if self.literal.is_empty() && self.fuzzy_terms.is_empty() {
            return search.to_string();
        }
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for re in &self.literal {
            for m in re.find_iter(search) {
                spans.push((m.start(), m.end()));
            }
        }
        if !self.fuzzy_terms.is_empty() {
            for m in word_re().find_iter(search) {
                let word_lower = m.as_str().to_lowercase();
                let word_chars = word_lower.chars().count();
                if word_chars < MIN_FUZZY_LEN {
                    continue;
                }
                let Some(word_first) = word_lower.chars().next() else {
                    continue;
                };
                for term in &self.fuzzy_terms {
                    if word_first != term.first {
                        continue;
                    }
                    let dist = damerau_levenshtein(&word_lower, &term.lowered);
                    if dist > MAX_FUZZY_EDITS {
                        continue;
                    }
                    // Char count (not bytes) so accented terms aren't penalised.
                    let max_len = word_chars.max(term.chars);
                    let sim = 1.0 - (dist as f64 / max_len as f64);
                    if sim > FUZZY_SIMILARITY_THRESHOLD {
                        spans.push((m.start(), m.end()));
                        break;
                    }
                }
            }
        }
        apply_spans(search, spans)
    }
}

fn apply_spans(search: &str, mut spans: Vec<(usize, usize)>) -> String {
    if spans.is_empty() {
        return search.to_string();
    }
    // Sort + sweep-merge so overlapping spans union; one-pass emit so
    // the placeholder isn't re-scanned.
    spans.sort_by_key(|&(s, _)| s);
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(last) = merged.last_mut()
            && span.0 <= last.1
        {
            last.1 = last.1.max(span.1);
            continue;
        }
        merged.push(span);
    }
    let mut out = String::with_capacity(search.len());
    let mut cursor = 0;
    for (start, end) in merged {
        out.push_str(&search[cursor..start]);
        out.push_str(REDACTED);
        cursor = end;
    }
    out.push_str(&search[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(search: &str, terms: &[String]) -> String {
        Redactor::new(terms).apply(search)
    }

    #[test]
    fn no_terms_passes_through() {
        assert_eq!(apply("brecconary shop", &[]), "brecconary shop");
        assert_eq!(
            apply("brecconary shop", &["zoma".to_string()]),
            "brecconary shop"
        );
    }

    #[test]
    fn substring_multi_word() {
        let terms = vec!["princess gwaelin".to_string()];
        assert_eq!(
            apply("rescue princess gwaelin tonight", &terms),
            "rescue [REDACTED] tonight"
        );
    }

    #[test]
    fn substring_case_insensitive() {
        let terms = vec!["princess gwaelin".to_string()];
        assert_eq!(
            apply("Rescue Princess Gwaelin Tonight", &terms),
            "Rescue [REDACTED] Tonight"
        );
    }

    #[test]
    fn fuzzy_typo_insertion() {
        let terms = vec!["dragonlord".to_string()];
        assert_eq!(apply("dragonlordd castle", &terms), "[REDACTED] castle");
    }

    #[test]
    fn fuzzy_typo_transposition() {
        let terms = vec!["dragonlord".to_string()];
        assert_eq!(
            apply("the draognlord castle", &terms),
            "the [REDACTED] castle"
        );
    }

    #[test]
    fn multiple_terms() {
        let terms = vec!["erdrick".to_string(), "king lorik".to_string()];
        assert_eq!(
            apply("erdrick met king lorik", &terms),
            "[REDACTED] met [REDACTED]"
        );
    }

    #[test]
    fn overlapping_spans_merged() {
        let terms = vec!["erd".to_string(), "drick".to_string()];
        assert_eq!(apply("erdrick", &terms), "[REDACTED]");
    }

    #[test]
    fn short_term_skips_fuzzy() {
        // "kol" < MIN_FUZZY_LEN; only the exact substring fires.
        let terms = vec!["kol".to_string()];
        assert_eq!(apply("kol townsfolk", &terms), "[REDACTED] townsfolk");
        assert_eq!(apply("kil townsfolk", &terms), "kil townsfolk");
    }

    #[test]
    fn short_term_below_min_fuzzy_len_skips_fuzzy() {
        let terms = vec!["kol".to_string()];
        assert_eq!(apply("kil", &terms), "kil");
        assert_eq!(apply("kol", &terms), "[REDACTED]");
    }

    #[test]
    fn fuzzy_first_letter_must_match() {
        let terms = vec!["dragonlord".to_string()];
        assert_eq!(apply("qragonlord castle", &terms), "qragonlord castle");
        assert_eq!(apply("draognlord castle", &terms), "[REDACTED] castle");
    }

    #[test]
    fn fuzzy_caps_at_max_edits_for_long_terms() {
        // 21-char term; 4 edits passes the proportional gate (0.81) but
        // the absolute cap (3) blocks.
        let terms = vec!["thequickbrownfoxjumps".to_string()];
        assert_eq!(apply("thequckbrwnfoxjmps here", &terms), "[REDACTED] here");
        assert_eq!(
            apply("thequckbrwnfoxjmp here", &terms),
            "thequckbrwnfoxjmp here"
        );
    }

    #[test]
    fn empty_term_ignored() {
        let terms = vec!["".to_string()];
        assert_eq!(apply("erdrick", &terms), "erdrick");
    }

    #[test]
    fn placeholder_not_recursively_redacted() {
        let terms = vec!["gwaelin".to_string(), "redacted".to_string()];
        assert_eq!(apply("rescue gwaelin", &terms), "rescue [REDACTED]");
    }

    #[test]
    fn redactor_is_reusable_across_inputs() {
        let r = Redactor::new(&["gwaelin".to_string()]);
        assert_eq!(r.apply("rescue gwaelin"), "rescue [REDACTED]");
        assert_eq!(r.apply("warn gwaelin"), "warn [REDACTED]");
        assert_eq!(r.apply("no match here"), "no match here");
    }
}
