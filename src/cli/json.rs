//! Tiny JSON encoders for the `--json` output mode. Hand-rolled to avoid
//! pulling in serde for a handful of well-shaped objects.

pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn array(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| string(s)).collect();
    format!("[{}]", parts.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_escapes() {
        assert_eq!(
            string("King Lorik says, \"Descendant of Erdrick, listen now to my words.\""),
            "\"King Lorik says, \\\"Descendant of Erdrick, listen now to my words.\\\"\""
        );
        assert_eq!(string("erdrick\ngwaelin"), "\"erdrick\\ngwaelin\"");
    }

    #[test]
    fn array_joins() {
        assert_eq!(
            array(&["erdrick".into(), "gwaelin".into()]),
            r#"["erdrick","gwaelin"]"#.to_string()
        );
        assert_eq!(array(&[]), "[]");
    }
}
