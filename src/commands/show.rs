//! `show w` (warranty, GPL sections 15-17) and `show c` (full license).

use crate::cli::args::{Args, ShowSection};
use crate::cli::error::AppError;
use crate::cli::output::Output;

const LICENSE_TEXT: &str = include_str!("../../LICENSE");

/// GPL sections 15-17, sliced out of the embedded LICENSE at compile time so a
/// malformed LICENSE fails the build, not a release-time `show w` invocation.
const WARRANTY_SECTION: &str = {
    const fn find(hay: &[u8], needle: &[u8], from: usize) -> usize {
        let mut i = from;
        while i + needle.len() <= hay.len() {
            let mut j = 0;
            while j < needle.len() && hay[i + j] == needle[j] {
                j += 1;
            }
            if j == needle.len() {
                return i;
            }
            i += 1;
        }
        panic!("LICENSE anchor not found. Has the file been edited?");
    }
    let bytes = LICENSE_TEXT.as_bytes();
    let start = find(bytes, b"15. Disclaimer of Warranty.", 0);
    let mut end = find(bytes, b"END OF TERMS AND CONDITIONS", start);
    while end > start && matches!(bytes[end - 1], b' ' | b'\n' | b'\r' | b'\t') {
        end -= 1;
    }
    let (_, rest) = LICENSE_TEXT.split_at(start);
    let (out, _) = rest.split_at(end - start);
    out
};

pub fn run(_args: &Args, section: ShowSection, out: &Output) -> Result<(), AppError> {
    let (id, body) = match section {
        ShowSection::Warranty => ("warranty", WARRANTY_SECTION),
        ShowSection::Conditions => ("conditions", LICENSE_TEXT.trim_end_matches('\n')),
    };
    if out.is_json() {
        out.data(format!(r#"{{"section":"{id}"}}"#));
    } else {
        out.data(body);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_text_is_the_gpl_v3() {
        assert!(LICENSE_TEXT.contains("GNU GENERAL PUBLIC LICENSE"));
        assert!(LICENSE_TEXT.contains("Version 3, 29 June 2007"));
    }

    #[test]
    fn embedded_text_is_non_trivial() {
        assert!(
            LICENSE_TEXT.len() > 30_000,
            "LICENSE looks truncated ({} bytes)",
            LICENSE_TEXT.len()
        );
    }

    #[test]
    fn warranty_section_starts_at_section_15() {
        assert!(WARRANTY_SECTION.starts_with("15. Disclaimer of Warranty."));
    }

    #[test]
    fn warranty_section_includes_through_section_17() {
        assert!(WARRANTY_SECTION.contains("16. Limitation of Liability."));
        assert!(WARRANTY_SECTION.contains("17. Interpretation of Sections 15 and 16."));
    }

    #[test]
    fn warranty_section_stops_before_terms_end_banner() {
        assert!(!WARRANTY_SECTION.contains("END OF TERMS AND CONDITIONS"));
        assert!(!WARRANTY_SECTION.contains("How to Apply These Terms"));
    }

    #[test]
    fn warranty_section_is_a_small_fraction_of_the_full_license() {
        assert!(WARRANTY_SECTION.len() < LICENSE_TEXT.len() / 4);
        assert!(WARRANTY_SECTION.len() > 500);
    }
}
