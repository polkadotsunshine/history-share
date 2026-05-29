//! `share` pipeline: history -> extract -> redact -> confirm -> post -> persist.
//! `--dry-run` never persists. `last_used` bumps only on a completed review;
//! quit still saves any new redact terms but not the watermark.

mod browser_history;
mod extract_searches;
mod post_online;
mod post_plan;
mod prompt;
mod redact;
mod search_urls;
mod since;

use std::io::{self, IsTerminal};

use crate::cli::args::Args;
use crate::cli::error::{self, AppError, EX_DATAERR, EX_IOERR, EX_NOINPUT};
use crate::cli::output::Output;
use crate::config::{self, Config};
use crate::oauth;

use post_plan::{PostPlan, emit_dry_run, emit_post_result};

pub fn run(args: &Args, out: &Output) -> Result<(), AppError> {
    let mut cfg = load_config(args, out)?;
    if !args.dry_run {
        cfg.validate_for_share()
            .map_err(error::missing_credentials)?;
    }

    let urls = read_history(args, &cfg, out)?;
    let searches = extract(&urls, out);

    if searches.is_empty() {
        return finish_skip(args, &mut cfg, out, SkipReason::NoMatches, false);
    }

    let (to_post, quit) = confirm(searches, args, &mut cfg, out)?;
    if to_post.is_empty() {
        return finish_skip(args, &mut cfg, out, SkipReason::AllSkipped, quit);
    }

    let plan = PostPlan::resolve(args, &cfg);

    if args.dry_run {
        emit_dry_run(&to_post, &plan, out);
    } else {
        refresh_token_if_needed(args, &mut cfg, out);
        publish(&to_post, &cfg, &plan, out)?;
        if !quit {
            cfg.bump_last_used();
        }
        persist(args, &cfg, out);
    }
    Ok(())
}

/// Renew an expired OAuth2 access token before posting, when we have a
/// refresh token and app creds. Best-effort: a failure here is only a
/// warning -- the existing token might still work, and if it doesn't the
/// post itself yields a clearer 401 with a re-auth hint. A successful
/// refresh is persisted immediately so the new token survives even if the
/// subsequent post fails.
fn refresh_token_if_needed(args: &Args, cfg: &mut Config, out: &Output) {
    if !cfg.token_expired(config::now_unix()) || !cfg.can_refresh() {
        return;
    }
    out.verbose("access token expired; refreshing via stored refresh token");
    match oauth::refresh(
        &cfg.tumblr_consumer_key,
        &cfg.tumblr_consumer_secret,
        &cfg.tumblr_refresh_token,
    ) {
        Ok(tokens) => {
            cfg.tumblr_token_expires = tokens.expires_at(config::now_unix());
            cfg.tumblr_key = tokens.access_token;
            if !tokens.refresh_token.is_empty() {
                cfg.tumblr_refresh_token = tokens.refresh_token;
            }
            persist(args, cfg, out);
            out.verbose("access token refreshed");
        }
        Err(e) => out.warn(format!(
            "could not refresh access token ({e}); trying the existing token. \
             Re-run `history-share auth` if posting fails"
        )),
    }
}

fn load_config(args: &Args, out: &Output) -> Result<Config, AppError> {
    match config::load(&args.config_path) {
        Ok(c) => {
            out.verbose(format!("config: {}", args.config_path.display()));
            Ok(c)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && args.dry_run => {
            out.warn(format!(
                "no config at {}. using defaults for --dry-run",
                out.path(args.config_path.display())
            ));
            Ok(Config::default())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(AppError::new(
            format!("no config at {}", args.config_path.display()),
            EX_NOINPUT,
        )
        .hint("run `history-share init` to create a starter template")
        .hint("or pass --config PATH to use a different location")),
        Err(e) => Err(AppError::new(
            format!("read config {}: {e}", args.config_path.display()),
            EX_DATAERR,
        )),
    }
}

fn read_history(args: &Args, cfg: &Config, out: &Output) -> Result<Vec<String>, AppError> {
    let places = browser_history::locate_db(args.profile.as_deref()).ok_or_else(|| {
        let mut err = AppError::new("could not locate Firefox places.sqlite", EX_NOINPUT)
            .hint("pass --profile PATH to point at a profile directory or a .sqlite file");
        if args.profile.is_some() {
            err = err.hint("the --profile path doesn't contain a places.sqlite file");
        } else {
            // List candidate roots that exist; hide empty ones.
            let roots = browser_history::searched_roots();
            if !roots.is_empty() {
                let listed = roots
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                err = err.hint(format!("checked: {listed}"));
            } else {
                err = err.hint("none of the default Firefox profile roots exist on this machine");
            }
        }
        err
    })?;
    out.verbose(format!("places: {}", places.display()));

    let tmpdir = tempfile::tempdir()
        .map_err(|e| AppError::new(format!("create temp dir: {e}"), EX_IOERR))?;
    let temp_db = tmpdir.path().join("places.sqlite");
    browser_history::copy_db(&places, &temp_db)
        .map_err(|e| AppError::new(format!("copy places.sqlite: {e}"), EX_IOERR))?;

    let now_secs = config::now_unix();
    out.info(format!(
        "scanning Firefox history from {}",
        since::describe(cfg.last_used, args.since_window, now_secs)
    ));

    let since_micros = config::since_micros(cfg.last_used, args.since_window, now_secs);
    let urls = browser_history::read_urls(&temp_db, since_micros).map_err(|e| {
        AppError::new(format!("query places.sqlite: {e}"), EX_DATAERR)
            .hint("Firefox may have an incompatible schema; verify the profile path")
    })?;
    out.verbose(format!("{} url(s) in window", urls.len()));
    Ok(urls)
}

fn extract(urls: &[String], out: &Output) -> Vec<String> {
    // Per-site counts (`-d`) + per-item attribution (`-dd`).
    let mut by_site: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut searches = extract_searches::from_urls_traced(urls, |site, term| {
        let label = if site.is_empty() { "default" } else { site };
        *by_site.entry(label.to_string()).or_insert(0) += 1;
        out.debug(format!("site {label}: {term:?}"));
    });
    let extracted = searches.len();
    extract_searches::dedupe(&mut searches);
    out.verbose(format!(
        "{} search(es) extracted, {} after dedupe",
        extracted,
        searches.len()
    ));
    if !by_site.is_empty() {
        let breakdown = by_site
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.verbose(format!("by site: {breakdown}"));
    }
    searches
}

fn confirm(
    candidates: Vec<String>,
    args: &Args,
    cfg: &mut Config,
    out: &Output,
) -> Result<(Vec<String>, bool), AppError> {
    // Skip the prompt if asked (`--no-input`/`-y`) or stdin isn't a TTY.
    let skip_prompt = args.no_input || !io::stdin().is_terminal();
    if skip_prompt {
        if !args.no_input {
            out.verbose("stdin is not a tty; running non-interactively");
        }
        let redactor = redact::Redactor::new(&cfg.redact);
        let redacted: Vec<String> = candidates.iter().map(|s| redactor.apply(s)).collect();
        let changed = redacted
            .iter()
            .zip(&candidates)
            .filter(|(r, o)| r != o)
            .count();
        out.verbose(format!("{} item(s) redacted", changed));
        return Ok((redacted, false));
    }

    let outcome = prompt::confirm(&candidates, &cfg.redact, args.batch, out)
        .map_err(|e| AppError::new(format!("interactive prompt: {e}"), EX_IOERR))?;

    // Move (not clone) outcome.new_redact into cfg.redact, case-insensitive.
    let mut added = 0;
    for p in outcome.new_redact {
        if !cfg.redact.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
            cfg.redact.push(p);
            added += 1;
        }
    }
    if added > 0 {
        // Persist immediately. `r TEXT` must survive a later quit or
        // publish failure that would short-circuit the end-of-run save.
        // `last_used` is untouched; only a real share moves the watermark.
        persist(args, cfg, out);
        let msg = format!("saved {added} new redact term(s) to config");
        if outcome.quit {
            out.info(msg);
        } else {
            out.verbose(msg);
        }
    }
    Ok((outcome.kept, outcome.quit))
}

fn publish(
    items: &[String],
    cfg: &Config,
    plan: &PostPlan<'_>,
    out: &Output,
) -> Result<(), AppError> {
    out.info(format!(
        "{} {} item(s) to {}...",
        plan.action_verb(),
        out.bold(items.len()),
        out.bold(&cfg.tumblr_blog)
    ));
    post_online::send(
        &cfg.tumblr_key,
        &cfg.tumblr_blog,
        items,
        &plan.tags,
        plan.state.as_tumblr_str(),
        plan.publish_on,
        out,
    )
    .map_err(|e| error::from_tumblr(e, cfg))?;
    emit_post_result(items, &cfg.tumblr_blog, plan, out);
    Ok(())
}

/// Save `cfg`. Callers bump `last_used` first on real completed shares.
fn persist(args: &Args, cfg: &Config, out: &Output) {
    if let Err(e) = config::save(&args.config_path, cfg) {
        out.warn(format!(
            "could not save config to {}: {e}",
            out.path(args.config_path.display())
        ));
    }
}

// ---- terminal "we didn't post anything" branches ----

enum SkipReason {
    NoMatches,
    AllSkipped,
}

impl SkipReason {
    fn json_key(&self) -> &'static str {
        match self {
            SkipReason::NoMatches => "no_matches",
            SkipReason::AllSkipped => "all_skipped",
        }
    }
}

fn finish_skip(
    args: &Args,
    cfg: &mut Config,
    out: &Output,
    reason: SkipReason,
    quit: bool,
) -> Result<(), AppError> {
    if out.is_json() {
        out.data(format!(
            r#"{{"posted":0,"reason":"{}"}}"#,
            reason.json_key()
        ));
    } else {
        match reason {
            SkipReason::NoMatches => out.info("no matching searches in that window"),
            SkipReason::AllSkipped => out.info("nothing to post after review"),
        }
    }
    if !args.dry_run {
        if !quit {
            cfg.bump_last_used();
        }
        persist(args, cfg, out);
    }
    Ok(())
}
