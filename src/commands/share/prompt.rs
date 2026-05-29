//! Batched confirmation prompt (stderr; TTY only).
//! Commands per batch: Enter/y=confirm, `s N...`=toggle skip,
//! `r TEXT`=add redact, q=quit. Quit suppresses the `last_used` bump
//! via [`PromptOutcome::quit`] so the same window is re-reviewed next run.

use std::io::{self, BufRead, Write};

use super::redact::{self, Redactor};
use crate::cli::output::Output;

pub(super) struct PromptOutcome {
    pub kept: Vec<String>,
    pub new_redact: Vec<String>,
    /// Set on `q`/EOF. Callers should skip the `last_used` bump.
    pub quit: bool,
}

pub(super) fn confirm(
    candidates: &[String],
    starting_redact: &[String],
    batch: usize,
    out: &Output,
) -> io::Result<PromptOutcome> {
    confirm_with(io::stdin().lock(), candidates, starting_redact, batch, out)
}

/// [`confirm`] with injected reader (for tests).
fn confirm_with<R: BufRead>(
    mut reader: R,
    candidates: &[String],
    starting_redact: &[String],
    batch: usize,
    out: &Output,
) -> io::Result<PromptOutcome> {
    let total = candidates.len();
    let mut active_redact: Vec<String> = starting_redact.to_vec();
    let mut new_redact: Vec<String> = Vec::new();
    let mut kept: Vec<String> = Vec::new();

    if total == 0 {
        return Ok(PromptOutcome {
            kept,
            new_redact,
            quit: false,
        });
    }

    // `--batch 0` -> one batch of everything.
    let batch_size = if batch == 0 { total } else { batch.min(total) };
    let num_batches = total.div_ceil(batch_size);

    out.info(format!(
        "{} search(es) to review in {} batch(es) of up to {}.",
        out.bold(total),
        out.bold(num_batches),
        out.bold(batch_size),
    ));
    out.info(format!(
        "  Enter / {} = confirm batch | {} = quit",
        out.good("y"),
        out.danger("q"),
    ));
    out.info(format!(
        "  {} N [M ...] = toggle skip on item(s) | {} TEXT = add redact",
        out.dim("s"),
        out.caution("r"),
    ));

    let mut stderr = io::stderr();

    let mut redactor = Redactor::new(&active_redact);

    let mut start = 0;
    let mut batch_idx = 0;
    while start < total {
        let end = (start + batch_size).min(total);
        let slice = &candidates[start..end];
        let mut skipped = vec![false; slice.len()];

        writeln!(stderr)?;
        if num_batches > 1 {
            writeln!(
                stderr,
                "{}",
                out.bold(format!(
                    "batch {}/{} -- items {}-{}:",
                    batch_idx + 1,
                    num_batches,
                    start + 1,
                    end,
                ))
            )?;
        }
        print_batch(&mut stderr, slice, &skipped, &redactor, out)?;

        loop {
            write!(stderr, "  > ")?;
            stderr.flush()?;

            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(PromptOutcome {
                    kept,
                    new_redact,
                    quit: true,
                });
            }
            let line = line.trim();

            let mut parts = line.splitn(2, char::is_whitespace);
            let cmd = parts.next().unwrap_or("").to_lowercase();
            let rest = parts.next().unwrap_or("").trim();

            match cmd.as_str() {
                "" | "y" | "yes" => {
                    for (i, orig) in slice.iter().enumerate() {
                        if !skipped[i] {
                            kept.push(redactor.apply(orig));
                        }
                    }
                    break;
                }
                "q" | "quit" => {
                    return Ok(PromptOutcome {
                        kept,
                        new_redact,
                        quit: true,
                    });
                }
                "s" | "skip" => {
                    let mut changed = false;
                    let mut bad: Vec<String> = Vec::new();
                    let mut any_token = false;
                    for tok in rest.split_whitespace() {
                        any_token = true;
                        match tok.parse::<usize>() {
                            Ok(n) if n >= 1 && n <= slice.len() => {
                                skipped[n - 1] = !skipped[n - 1];
                                changed = true;
                            }
                            _ => bad.push(tok.to_string()),
                        }
                    }
                    if !any_token {
                        writeln!(
                            stderr,
                            "  {} `s` needs one or more item numbers, e.g. `s 1 3 7` (valid: 1-{})",
                            out.danger("?"),
                            slice.len(),
                        )?;
                    } else if !bad.is_empty() {
                        writeln!(
                            stderr,
                            "  {} ignored: {} (valid range 1-{})",
                            out.danger("?"),
                            bad.join(", "),
                            slice.len(),
                        )?;
                    }
                    if changed {
                        print_batch(&mut stderr, slice, &skipped, &redactor, out)?;
                    }
                }
                "r" | "redact" => {
                    if rest.is_empty() {
                        writeln!(
                            stderr,
                            "  {} `r` needs the text to redact, e.g. `r my-name`",
                            out.danger("?"),
                        )?;
                        continue;
                    }
                    if !active_redact.iter().any(|x| x.eq_ignore_ascii_case(rest)) {
                        active_redact.push(rest.to_string());
                        new_redact.push(rest.to_string());
                        redactor = Redactor::new(&active_redact);
                    }
                    print_batch(&mut stderr, slice, &skipped, &redactor, out)?;
                }
                _ => {
                    writeln!(
                        stderr,
                        "  {} unknown command '{}' -- try Enter, y, s N [M ...], r TEXT, or q",
                        out.danger("?"),
                        cmd,
                    )?;
                }
            }
        }

        start = end;
        batch_idx += 1;
    }

    Ok(PromptOutcome {
        kept,
        new_redact,
        quit: false,
    })
}

/// Numbered list; right-aligned width; dim/skip marker; redacted items
/// show `orig -> redacted` so the span is verifiable.
fn print_batch(
    stderr: &mut io::Stderr,
    slice: &[String],
    skipped: &[bool],
    redactor: &Redactor,
    out: &Output,
) -> io::Result<()> {
    let width = slice.len().to_string().len();
    for (i, orig) in slice.iter().enumerate() {
        let n = i + 1;
        let shown = redactor.apply(orig);
        let was_redacted = shown != *orig;
        if skipped[i] {
            if was_redacted {
                writeln!(
                    stderr,
                    "  {:>width$}. {} {} {}  {}",
                    n,
                    out.dim(orig),
                    out.dim("->"),
                    out.dim(&shown),
                    out.dim("[skipped]"),
                )?;
            } else {
                writeln!(
                    stderr,
                    "  {:>width$}. {}  {}",
                    n,
                    out.dim(orig),
                    out.dim("[skipped]"),
                )?;
            }
        } else if was_redacted {
            let display = highlight_redactions(&shown, out);
            writeln!(
                stderr,
                "  {:>width$}. {} {} {display}",
                n,
                out.dim(orig),
                out.dim("->"),
            )?;
        } else {
            writeln!(stderr, "  {:>width$}. {orig}", n)?;
        }
    }
    Ok(())
}

fn highlight_redactions(s: &str, out: &Output) -> String {
    s.replace(redact::REDACTED, &out.caution(redact::REDACTED))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::output::ColorMode;
    use std::io::Cursor;

    fn silent_out() -> Output {
        Output::new(-1, ColorMode::Never, false)
    }

    fn run(
        script: &str,
        candidates: &[&str],
        redact_terms: &[&str],
        batch: usize,
    ) -> PromptOutcome {
        let cands: Vec<String> = candidates.iter().map(|s| s.to_string()).collect();
        let terms: Vec<String> = redact_terms.iter().map(|s| s.to_string()).collect();
        confirm_with(
            Cursor::new(script.as_bytes()),
            &cands,
            &terms,
            batch,
            &silent_out(),
        )
        .expect("scripted prompt should not error")
    }

    #[test]
    fn empty_candidates_short_circuit() {
        let out = silent_out();
        let outcome = confirm(&[], &[], 10, &out).unwrap();
        assert!(outcome.kept.is_empty());
        assert!(outcome.new_redact.is_empty());
        assert!(!outcome.quit);
    }

    #[test]
    fn confirm_keeps_all_when_user_hits_enter() {
        let outcome = run("\n", &["erdrick", "gwaelin", "lorik"], &[], 15);
        assert_eq!(outcome.kept.len(), 3);
        assert_eq!(outcome.kept[0], "erdrick");
        assert!(!outcome.quit);
        assert!(outcome.new_redact.is_empty());
    }

    #[test]
    fn explicit_y_confirms_batch() {
        let outcome = run("y\n", &["slime", "drakee"], &[], 15);
        assert_eq!(
            outcome.kept,
            vec!["slime".to_string(), "drakee".to_string()]
        );
        assert!(!outcome.quit);
    }

    #[test]
    fn yes_alias_works() {
        let outcome = run("yes\n", &["metal slime"], &[], 15);
        assert_eq!(outcome.kept, vec!["metal slime".to_string()]);
    }

    #[test]
    fn quit_returns_quit_true_and_keeps_nothing() {
        let outcome = run("q\n", &["erdrick", "gwaelin"], &[], 15);
        assert!(outcome.quit);
        assert!(outcome.kept.is_empty());
    }

    #[test]
    fn quit_long_form_works() {
        let outcome = run("quit\n", &["ghost"], &[], 15);
        assert!(outcome.quit);
    }

    #[test]
    fn eof_is_treated_as_quit() {
        let outcome = run("", &["erdrick"], &[], 15);
        assert!(outcome.quit);
        assert!(outcome.kept.is_empty());
    }

    #[test]
    fn skip_toggles_single_item_then_confirm() {
        let outcome = run("s 2\ny\n", &["erdrick", "gwaelin", "lorik"], &[], 15);
        assert_eq!(
            outcome.kept,
            vec!["erdrick".to_string(), "lorik".to_string()]
        );
    }

    #[test]
    fn skip_multiple_indices_in_one_command() {
        let outcome = run("s 1 3\ny\n", &["erdrick", "gwaelin", "lorik"], &[], 15);
        assert_eq!(outcome.kept, vec!["gwaelin".to_string()]);
    }

    #[test]
    fn skip_is_idempotent_toggle() {
        let outcome = run("s 1\ns 1\ny\n", &["erdrick", "gwaelin"], &[], 15);
        assert_eq!(
            outcome.kept,
            vec!["erdrick".to_string(), "gwaelin".to_string()]
        );
    }

    #[test]
    fn skip_out_of_range_is_ignored() {
        let outcome = run("s 99\ny\n", &["erdrick"], &[], 15);
        assert_eq!(outcome.kept, vec!["erdrick".to_string()]);
    }

    #[test]
    fn skip_with_no_args_re_prompts() {
        let outcome = run("s\ny\n", &["erdrick"], &[], 15);
        assert_eq!(outcome.kept, vec!["erdrick".to_string()]);
    }

    #[test]
    fn redact_adds_term_and_applies_to_output() {
        let outcome = run("r gwaelin\ny\n", &["rescue gwaelin"], &[], 15);
        assert_eq!(outcome.kept, vec!["rescue [REDACTED]".to_string()]);
        assert_eq!(outcome.new_redact, vec!["gwaelin".to_string()]);
    }

    #[test]
    fn redact_alias_long_form() {
        let outcome = run("redact dragonlord\ny\n", &["fight the dragonlord"], &[], 15);
        assert_eq!(outcome.kept, vec!["fight the [REDACTED]".to_string()]);
        assert_eq!(outcome.new_redact, vec!["dragonlord".to_string()]);
    }

    #[test]
    fn redact_no_text_re_prompts_without_adding() {
        let outcome = run("r\ny\n", &["the dragonlord"], &[], 15);
        assert_eq!(outcome.kept, vec!["the dragonlord".to_string()]);
        assert!(outcome.new_redact.is_empty());
    }

    #[test]
    fn redact_does_not_re_add_existing_term_case_insensitive() {
        let outcome = run("r GWAELIN\ny\n", &["rescue gwaelin"], &["gwaelin"], 15);
        assert_eq!(outcome.kept, vec!["rescue [REDACTED]".to_string()]);
        assert!(outcome.new_redact.is_empty());
    }

    #[test]
    fn starting_redact_terms_apply() {
        let outcome = run("y\n", &["rescue gwaelin"], &["gwaelin"], 15);
        assert_eq!(outcome.kept, vec!["rescue [REDACTED]".to_string()]);
    }

    #[test]
    fn unknown_command_re_prompts() {
        let outcome = run("cast healmore\ny\n", &["erdrick"], &[], 15);
        assert_eq!(outcome.kept, vec!["erdrick".to_string()]);
    }

    #[test]
    fn batched_review_handles_multiple_batches() {
        let outcome = run("y\ny\n", &["slime", "drakee", "ghost", "magician"], &[], 2);
        assert_eq!(outcome.kept.len(), 4);
    }

    #[test]
    fn quit_in_second_batch_keeps_first_batch_items() {
        let outcome = run("y\nq\n", &["slime", "drakee", "ghost", "magician"], &[], 2);
        assert!(outcome.quit);
        assert_eq!(
            outcome.kept,
            vec!["slime".to_string(), "drakee".to_string()]
        );
    }

    #[test]
    fn batch_zero_collapses_to_single_batch() {
        let outcome = run("y\n", &["a", "b", "c", "d", "e"], &[], 0);
        assert_eq!(outcome.kept.len(), 5);
    }

    #[test]
    fn redact_added_then_quit_still_returns_new_redact() {
        let outcome = run(
            "r dragonlord\nq\n",
            &["the dragonlord", "and the slime"],
            &[],
            15,
        );
        assert!(outcome.quit);
        assert!(outcome.kept.is_empty());
        assert_eq!(outcome.new_redact, vec!["dragonlord".to_string()]);
    }

    #[test]
    fn redact_added_then_eof_still_returns_new_redact() {
        let outcome = run("r dragonlord\n", &["the dragonlord"], &[], 15);
        assert!(outcome.quit);
        assert_eq!(outcome.new_redact, vec!["dragonlord".to_string()]);
    }

    #[test]
    fn redact_added_in_first_batch_carries_to_second() {
        let outcome = run(
            "r gwaelin\ny\ny\n",
            &["rescue gwaelin", "warn gwaelin"],
            &[],
            1,
        );
        assert_eq!(
            outcome.kept,
            vec![
                "rescue [REDACTED]".to_string(),
                "warn [REDACTED]".to_string(),
            ]
        );
        assert_eq!(outcome.new_redact, vec!["gwaelin".to_string()]);
    }

    #[test]
    fn command_input_is_case_insensitive() {
        let outcome = run("Y\n", &["erdrick"], &[], 15);
        assert_eq!(outcome.kept, vec!["erdrick".to_string()]);
    }

    #[test]
    fn highlight_redactions_paints_placeholder_when_color_on() {
        let out = Output::new(0, ColorMode::Always, false);
        let painted = highlight_redactions("rescue [REDACTED] now", &out);
        assert!(painted.contains("\x1b[33m[REDACTED]\x1b[0m"));
        assert!(painted.starts_with("rescue "));
        assert!(painted.ends_with(" now"));
    }

    #[test]
    fn highlight_redactions_noop_when_no_placeholder() {
        let out = Output::new(0, ColorMode::Always, false);
        assert_eq!(
            highlight_redactions("the rainbow drop", &out),
            "the rainbow drop"
        );
    }

    #[test]
    fn highlight_redactions_noop_when_color_off() {
        let out = Output::new(0, ColorMode::Never, false);
        assert_eq!(
            highlight_redactions("rescue [REDACTED] now", &out),
            "rescue [REDACTED] now"
        );
    }
}
