//! clap parsing. Top-level invocation runs share; subcommands set
//! [`Args::mode`] for the dispatcher in [`crate::main`].

use std::path::PathBuf;

use clap::builder::styling::{AnsiColor, Style, Styles};
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::cli::colors::{CYAN, RESET, YELLOW};
use crate::cli::output::ColorMode;
use crate::config::{self, PostState, SinceWindow};

#[derive(Copy, Clone)]
pub enum Mode {
    Share,
    Init {
        force: bool,
    },
    Path,
    /// Run the Tumblr OAuth2 flow and save the resulting tokens.
    Auth {
        /// Loopback port for the redirect server (must match the app's
        /// registered redirect URL).
        port: u16,
        /// Print the authorize URL instead of opening a browser.
        no_browser: bool,
        /// Force Tumblr's login screen even if a session is active.
        force_login: bool,
    },
    Show(ShowSection),
}

/// GPL `show w` / `show c`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ShowSection {
    /// Sections 15-17 (warranty disclaimer + liability).
    Warranty,
    /// Full license text.
    Conditions,
}

pub struct Args {
    pub mode: Mode,
    pub config_path: PathBuf,
    pub profile: Option<PathBuf>,
    pub dry_run: bool,
    pub no_input: bool,
    pub json: bool,
    pub verbosity: i8,
    pub color: ColorMode,
    pub since_window: SinceWindow,
    /// Override for `Config::post_state`. None = use config value.
    pub post_state: Option<PostState>,
    /// RFC 3339 timestamp; forces `state=queue`.
    pub publish_on: Option<String>,
    /// Items per review batch. 0 = single batch.
    pub batch: usize,
    /// Extra tags from `--tag`; merged on top of `Config::tags`.
    pub extra_tags: Vec<String>,
}

const DEFAULT_BATCH: usize = 15;

/// Default loopback port for the `auth` redirect server. Whatever this is,
/// the user must register `http://localhost:<port>/callback` on their app.
const DEFAULT_AUTH_PORT: u16 = 8080;

/// Build the `--help` epilogue. Uses the shared [`colors`](crate::cli::colors)
/// palette: yellow sections, cyan literals -- matching `warn:` and `path()` in
/// [`Output`](crate::cli::output::Output). ANSI codes here are zero display
/// width (clap's `strip_str`-based wrap preserves column alignment) and clap
/// strips them when color is off.
fn after_help_text() -> String {
    let h_on = format!("\x1b[{YELLOW}m");
    let l_on = format!("\x1b[{CYAN}m");

    format!(
        "\
{h_on}EXAMPLES:{RESET}
  {l_on}history-share init{RESET}                  Create a default config file
  {l_on}history-share auth{RESET}                  Authorize with Tumblr (OAuth2)
  {l_on}history-share auth --port 9090{RESET}      Use a different loopback port
  {l_on}history-share path{RESET}                  Print the resolved config path
  {l_on}history-share show w{RESET}                Print the GPL-3.0 warranty disclaimer
  {l_on}history-share show c{RESET}                Print the GPL-3.0 license conditions
  {l_on}$EDITOR \"$(history-share path)\"{RESET}     Open the config in your editor
  {l_on}history-share --dry-run{RESET}             Preview what would be posted
  {l_on}history-share --no-input{RESET}            Run unattended (e.g. from cron)
  {l_on}history-share -n --json | jq{RESET}        Machine-readable preview for scripting
  {l_on}history-share --profile ~/ff{RESET}        Use an alternate Firefox profile dir
  {l_on}history-share --since last-run{RESET}      Include everything since the last run
  {l_on}history-share --batch 5{RESET}             Review in batches of 5 (default 15)
  {l_on}history-share --batch 0{RESET}             Review every candidate in one batch
  {l_on}history-share --post-state published{RESET} Publish live (default is draft)
  {l_on}history-share --post-state queue{RESET}    Add to the blog's queue
  {l_on}history-share --publish-on{RESET}          Schedule for a specific time (queue)
      {l_on}2026-06-01T12:00:00Z{RESET}
  {l_on}history-share --tag original{RESET}        Attach an extra Tumblr tag (repeatable)

{h_on}CONFIGURATION:{RESET}
  Default path follows XDG: {l_on}$XDG_CONFIG_HOME/history-share/config.toml{RESET}
  Run `{l_on}history-share init{RESET}` to write a starter template at that path.

{h_on}EXIT CODES:{RESET}
  {l_on}0{RESET}   success
  {l_on}2{RESET}   usage (bad flags)
  {l_on}65{RESET}  config malformed
  {l_on}66{RESET}  required input missing (no config, no Firefox profile)
  {l_on}69{RESET}  tumblr unavailable
  {l_on}74{RESET}  filesystem error
"
    )
}

pub fn parse_args() -> Args {
    from_matches(&build_command().get_matches())
}

fn from_matches(m: &ArgMatches) -> Args {
    let config_path = m
        .get_one::<String>("config")
        .map(PathBuf::from)
        .unwrap_or_else(config::default_config_path);

    let profile = m.get_one::<String>("profile").map(PathBuf::from);

    let verbosity: i8 = if m.get_flag("quiet") {
        -1
    } else {
        m.get_count("verbose").min(2) as i8
    };

    let color = if m.get_flag("no-color") {
        ColorMode::Never
    } else {
        match m.get_one::<String>("color").map(String::as_str) {
            Some("always") => ColorMode::Always,
            Some("never") => ColorMode::Never,
            _ => ColorMode::Auto,
        }
    };

    let mode = match m.subcommand() {
        Some(("init", sub)) => Mode::Init {
            force: sub.get_flag("force"),
        },
        Some(("path", _)) => Mode::Path,
        Some(("auth", sub)) => Mode::Auth {
            port: sub
                .get_one::<u16>("port")
                .copied()
                .unwrap_or(DEFAULT_AUTH_PORT),
            no_browser: sub.get_flag("no-browser"),
            force_login: sub.get_flag("force-login"),
        },
        Some(("show", sub)) => {
            let section = match sub.get_one::<String>("section").map(String::as_str) {
                Some("w") => ShowSection::Warranty,
                Some("c") => ShowSection::Conditions,
                _ => unreachable!("clap value_parser restricts section to w|c"),
            };
            Mode::Show(section)
        }
        _ => Mode::Share,
    };

    let since_window = m
        .get_one::<String>("since")
        .and_then(|s| SinceWindow::parse(s))
        .unwrap_or(SinceWindow::Within(config::DEFAULT_WINDOW_SECS));

    let post_state = m
        .get_one::<String>("post-state")
        .and_then(|s| PostState::parse(s));

    let publish_on = m.get_one::<String>("publish-on").cloned();

    let batch = m
        .get_one::<usize>("batch")
        .copied()
        .unwrap_or(DEFAULT_BATCH);

    let extra_tags: Vec<String> = m
        .get_many::<String>("tag")
        .map(|vals| vals.cloned().collect())
        .unwrap_or_default();

    Args {
        mode,
        config_path,
        profile,
        dry_run: m.get_flag("dry-run"),
        no_input: m.get_flag("no-input"),
        json: m.get_flag("json"),
        verbosity,
        color,
        since_window,
        post_state,
        publish_on,
        batch,
        extra_tags,
    }
}

/// Surface check for `--since`: duration like `1d`/`2w`/`12h`, or
/// `last-run`. Parsed again in `from_matches` via `SinceWindow::parse`.
fn validate_since(s: &str) -> Result<String, String> {
    if SinceWindow::parse(s).is_some() {
        Ok(s.to_string())
    } else {
        Err(format!(
            "not a recognised window (expected e.g. `1d`, `2d`, `1w`, `12h`, or `last-run`): {s}"
        ))
    }
}

/// Surface RFC 3339 check; Tumblr does the strict parse. Catches obvious
/// typos (missing `T`/timezone) at the CLI layer instead of via a 400.
fn validate_rfc3339(s: &str) -> Result<String, String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$")
            .unwrap()
    });
    if re.is_match(s) {
        Ok(s.to_string())
    } else {
        Err(format!(
            "not an RFC 3339 timestamp (expected e.g. `2026-06-01T12:00:00Z`): {s}"
        ))
    }
}

/// Clap palette: yellow sections/usage, cyan literals, red errors.
/// Honors NO_COLOR/TTY automatically.
fn help_styles() -> Styles {
    Styles::styled()
        .header(
            Style::new()
                .bold()
                .underline()
                .fg_color(Some(AnsiColor::Yellow.into())),
        )
        .usage(
            Style::new()
                .bold()
                .underline()
                .fg_color(Some(AnsiColor::Yellow.into())),
        )
        .literal(Style::new().bold().fg_color(Some(AnsiColor::Cyan.into())))
        .placeholder(Style::new().fg_color(Some(AnsiColor::BrightBlack.into())))
        .error(Style::new().bold().fg_color(Some(AnsiColor::Red.into())))
        .valid(Style::new().fg_color(Some(AnsiColor::Green.into())))
        .invalid(Style::new().fg_color(Some(AnsiColor::Yellow.into())))
}

fn build_command() -> Command {
    Command::new(env!("CARGO_PKG_NAME"))
        .version(env!("CARGO_PKG_VERSION"))
        .styles(help_styles())
        .about("Share your recent browser searches to Tumblr")
        .long_about(
            "Reads recent Firefox history, extracts searches from DuckDuckGo, \
             YouTube, Wikipedia, and Tumblr URLs, redacts substrings matching the \
             redact list, prompts you to confirm each, and posts the rest to a \
             Tumblr blog. Run `history-share init` first to create a starter \
             config, then edit `tumblr_key` and `tumblr_blog` before running.",
        )
        .after_help(after_help_text())
        .next_line_help(false)
        // global: useful regardless of subcommand
        .arg(
            Arg::new("config")
                .short('c')
                .long("config")
                .value_name("PATH")
                .global(true)
                .help("Config file path")
                .long_help(
                    "Path to the config TOML. Defaults to \
                     $XDG_CONFIG_HOME/history-share/config.toml, then \
                     $APPDATA/history-share/config.toml, then \
                     ~/.config/history-share/config.toml, whichever env var is \
                     set first (one usually is, regardless of OS). Use \
                     `history-share init` to write a starter template at this path.",
                ),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .action(ArgAction::SetTrue)
                .global(true)
                .help("Emit JSON to stdout")
                .long_help(
                    "Switch stdout to machine-readable JSON. Status lines on \
                     stderr are suppressed. Each subcommand emits a single JSON \
                     object suitable for piping to `jq` or another structured \
                     tool.",
                ),
        )
        .arg(
            Arg::new("verbose")
                .short('d')
                .long("verbose")
                .action(ArgAction::Count)
                .global(true)
                .help("Verbose; -dd for debug")
                .long_help(
                    "Verbose output to stderr. Repeat for more detail.\n\n  \
                     -d   shows each pipeline step, per-engine extraction counts, \
                     and the number of redactions applied.\n  \
                     -dd  also prints individual extracted search terms and the \
                     full HTTP POST body before it's sent.\n\n\
                     Note: -dd shows the contents of your searches on stderr. \
                     Avoid -dd when capturing logs to a shared location. The \
                     short flag is `-d` rather than `-v` to avoid case-collision \
                     with `-V`/`--version`.",
                ),
        )
        .arg(
            Arg::new("quiet")
                .short('q')
                .long("quiet")
                .action(ArgAction::SetTrue)
                .conflicts_with("verbose")
                .global(true)
                .help("Suppress non-error output")
                .long_help(
                    "Suppress info, warning, success, and verbose lines on \
                     stderr. Errors and data on stdout are unaffected. Mutually \
                     exclusive with `-d`/`--verbose`.",
                ),
        )
        .arg(
            Arg::new("color")
                .long("color")
                .value_name("WHEN")
                .value_parser(["auto", "always", "never"])
                .default_value("auto")
                .hide_default_value(true)
                .hide_possible_values(true)
                .global(true)
                .help("Color: auto|always|never")
                .long_help(
                    "When to use ANSI color. `auto` (default) enables color when \
                     stderr is a TTY, NO_COLOR is unset, and TERM is not `dumb`. \
                     `always` forces it on; `never` forces it off.",
                ),
        )
        .arg(
            Arg::new("no-color")
                .long("no-color")
                .action(ArgAction::SetTrue)
                .global(true)
                .help("Disable color (also via NO_COLOR)")
                .long_help(
                    "Equivalent to `--color=never`. The NO_COLOR environment \
                     variable (any value) and TERM=dumb also disable color.",
                ),
        )
        // share-mode-only
        .arg(
            Arg::new("profile")
                .long("profile")
                .value_name("PATH")
                .help("Override Firefox profile lookup")
                .long_help(
                    "Path to a Firefox profile directory or a places.sqlite file \
                     directly. Overrides the default search, which checks the \
                     mac, Linux, and Windows profile roots in order regardless \
                     of OS.",
                ),
        )
        .arg(
            Arg::new("dry-run")
                .short('n')
                .long("dry-run")
                .action(ArgAction::SetTrue)
                .help("Print, don't post")
                .long_help(
                    "Print the items that would be posted, then exit without \
                     contacting Tumblr. Still updates `last_used` in the config \
                     so a subsequent normal run sees only newer history. Use \
                     `--config /tmp/scratch.toml` for a fully side-effect-free \
                     preview.",
                ),
        )
        .arg(
            Arg::new("no-input")
                .long("no-input")
                .alias("yes")
                .short('y')
                .action(ArgAction::SetTrue)
                .help("Skip confirmation (auto when non-TTY)")
                .long_help(
                    "Skip the interactive per-item confirmation prompt. \
                     Equivalent to (and aliased as) `--yes`. Already implied \
                     automatically when stdin is not a terminal (e.g. cron, \
                     pipes), so this flag is only needed when stdin IS a TTY \
                     and you want to bypass prompts anyway.",
                ),
        )
        .arg(
            Arg::new("batch")
                .long("batch")
                .value_name("N")
                .value_parser(clap::value_parser!(usize))
                .help("Items per review batch (default 15; 0 = all at once)")
                .long_help(
                    "Number of items shown per review batch in the \
                     interactive prompt. Each batch is displayed as a \
                     numbered list; type `y` to confirm and post the \
                     non-skipped items, `s N` to toggle skip on item N, \
                     `r TEXT` to add TEXT to the redact list (re-redacts and \
                     persists into later batches), or `q` to quit. Pass `0` \
                     to put every candidate in a single batch. Default: 15.",
                ),
        )
        .arg(
            Arg::new("post-state")
                .long("post-state")
                .value_name("STATE")
                .value_parser(["published", "draft", "queue"])
                .hide_possible_values(true)
                .help("Tumblr state: published|draft|queue")
                .long_help(
                    "What Tumblr should do with the post. Overrides the \
                     `post_state` config field.\n  \
                     draft      -- save as a draft, no posting (default)\n  \
                     published  -- go live immediately\n  \
                     queue      -- add to the blog's queue (use --publish-on to schedule a specific time)",
                ),
        )
        .arg(
            Arg::new("publish-on")
                .long("publish-on")
                .value_name("TIME")
                .value_parser(validate_rfc3339)
                .help("Schedule for RFC 3339 timestamp")
                .long_help(
                    "ISO 8601 / RFC 3339 timestamp at which Tumblr should \
                     publish the post (e.g. `2026-06-01T12:00:00Z`). Implies \
                     `--post-state queue` -- Tumblr only honors a publish \
                     time on queued posts.",
                ),
        )
        .arg(
            Arg::new("tag")
                .long("tag")
                .value_name("TAG")
                .action(ArgAction::Append)
                .help("Extra Tumblr tag (repeatable)")
                .long_help(
                    "Add an extra Tumblr tag for this run. Merges on top of \
                     the config's `tags` list. Repeat to add several: \
                     `--tag dragonquest --tag retro`. Tumblr caps tags at \
                     30 per post.",
                ),
        )
        .arg(
            Arg::new("since")
                .long("since")
                .value_name("WHEN")
                .value_parser(validate_since)
                .help("History window: 1d (default) | 2d | 1w | 12h | last-run")
                .long_help(
                    "How far back to scan Firefox history. Accepts a duration \
                     (`1d`, `2d`, `1w`, `12h`, ...) or `last-run`.\n\n  \
                     1d / 2w / 12h  -- cap on how far back to scan. \
                     `last_used` is honoured when it's more recent, so we \
                     don't re-scan visits posted on a prior run. Default: 1d.\n  \
                     last-run       -- everything since the last successful \
                     run, however far back that is.",
                ),
        )
        .subcommand(
            Command::new("init")
                .about("Write a default config template to the config path")
                .arg(
                    Arg::new("force")
                        .short('f')
                        .long("force")
                        .action(ArgAction::SetTrue)
                        .help("Overwrite an existing config file"),
                ),
        )
        .subcommand(
            Command::new("path")
                .about("Print the resolved config path to stdout"),
        )
        .subcommand(
            Command::new("auth")
                .about("Authorize with Tumblr (OAuth2) and save an access token")
                .long_about(
                    "Run the Tumblr OAuth2 authorization-code flow. Reads \
                     tumblr_consumer_key and tumblr_consumer_secret from the \
                     config (register an app at https://www.tumblr.com/oauth/apps \
                     to get them), opens the consent page in your browser, \
                     captures the redirect on a local loopback server, exchanges \
                     the code for tokens, and writes tumblr_key + a refresh token \
                     back to the config. The refresh token lets later runs renew \
                     the access token automatically.\n\n\
                     When registering the app, set both the Default callback URL \
                     and an OAuth2 redirect URL to \
                     `http://localhost:<port>/callback` (default port 8080); they \
                     must match exactly. Application Name / Website / Description \
                     can be anything.",
                )
                .arg(
                    Arg::new("port")
                        .long("port")
                        .value_name("PORT")
                        .value_parser(clap::value_parser!(u16))
                        .help("Loopback redirect port (default 8080)")
                        .long_help(
                            "TCP port for the local redirect server. The full \
                             redirect URL `http://localhost:<port>/callback` must \
                             match a redirect URL registered on your Tumblr app. \
                             Default: 8080.",
                        ),
                )
                .arg(
                    Arg::new("no-browser")
                        .long("no-browser")
                        .action(ArgAction::SetTrue)
                        .help("Print the authorize URL instead of opening a browser")
                        .long_help(
                            "Don't try to launch a browser; just print the \
                             authorize URL for you to open yourself. Useful over \
                             SSH (forward the port) or in minimal environments.",
                        ),
                )
                .arg(
                    Arg::new("force-login")
                        .long("force-login")
                        .action(ArgAction::SetTrue)
                        .help("Force Tumblr's login screen even if signed in")
                        .long_help(
                            "Add `force_login=true` to the authorize URL so \
                             Tumblr prompts for credentials even when a session \
                             is active. Handy for switching accounts.",
                        ),
                ),
        )
        .subcommand(
            Command::new("show")
                .about("Show parts of the bundled GPL-3.0 license")
                .long_about(
                    "Follows the GPL-3.0 \"How to Apply\" convention:\n  \
                     show w  -- the warranty disclaimer (sections 15-17)\n  \
                     show c  -- the conditions for redistribution (full license)",
                )
                .arg(
                    Arg::new("section")
                        .value_name("SECTION")
                        .value_parser(["w", "c"])
                        .hide_possible_values(true)
                        .required(true)
                        .help("`w` for warranty, `c` for conditions"),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse argv as if it were a fresh CLI invocation. The leading element is
    /// the program name (`history-share`, the call to arms from Tantegel).
    fn parse(argv: &[&str]) -> Args {
        let m = build_command()
            .try_get_matches_from(argv)
            .expect("argv should parse");
        from_matches(&m)
    }

    /// Try-parse returning the clap error directly. We don't round-trip through
    /// `from_matches` here because `Args` doesn't derive `Debug` (and need not,
    /// for production use), so `Result::unwrap_err` wouldn't be available.
    fn try_parse(argv: &[&str]) -> Result<ArgMatches, clap::Error> {
        build_command().try_get_matches_from(argv)
    }

    #[test]
    fn defaults_when_no_flags() {
        let a = parse(&["history-share"]);
        assert!(matches!(a.mode, Mode::Share));
        assert!(!a.dry_run);
        assert!(!a.no_input);
        assert!(!a.json);
        assert_eq!(a.verbosity, 0);
        assert!(matches!(a.color, ColorMode::Auto));
        assert_eq!(
            a.since_window,
            SinceWindow::Within(config::DEFAULT_WINDOW_SECS)
        );
        assert!(a.post_state.is_none());
        assert!(a.publish_on.is_none());
        assert_eq!(a.batch, DEFAULT_BATCH);
        assert!(a.profile.is_none());
    }

    #[test]
    fn init_subcommand_without_force() {
        let a = parse(&["history-share", "init"]);
        match a.mode {
            Mode::Init { force } => assert!(!force),
            _ => panic!("expected Mode::Init"),
        }
    }

    #[test]
    fn init_subcommand_with_force_flag() {
        let a = parse(&["history-share", "init", "--force"]);
        match a.mode {
            Mode::Init { force } => assert!(force),
            _ => panic!("expected Mode::Init"),
        }
    }

    #[test]
    fn init_subcommand_with_short_force() {
        let a = parse(&["history-share", "init", "-f"]);
        assert!(matches!(a.mode, Mode::Init { force: true }));
    }

    #[test]
    fn path_subcommand() {
        let a = parse(&["history-share", "path"]);
        assert!(matches!(a.mode, Mode::Path));
    }

    #[test]
    fn auth_subcommand_defaults() {
        let a = parse(&["history-share", "auth"]);
        match a.mode {
            Mode::Auth {
                port,
                no_browser,
                force_login,
            } => {
                assert_eq!(port, DEFAULT_AUTH_PORT);
                assert!(!no_browser);
                assert!(!force_login);
            }
            _ => panic!("expected Mode::Auth"),
        }
    }

    #[test]
    fn auth_subcommand_with_flags() {
        let a = parse(&[
            "history-share",
            "auth",
            "--port",
            "9090",
            "--no-browser",
            "--force-login",
        ]);
        match a.mode {
            Mode::Auth {
                port,
                no_browser,
                force_login,
            } => {
                assert_eq!(port, 9090);
                assert!(no_browser);
                assert!(force_login);
            }
            _ => panic!("expected Mode::Auth"),
        }
    }

    #[test]
    fn auth_rejects_non_numeric_port() {
        let err = try_parse(&["history-share", "auth", "--port", "alefgard"]).unwrap_err();
        assert!(matches!(
            err.kind(),
            clap::error::ErrorKind::ValueValidation
        ));
    }

    #[test]
    fn show_w_maps_to_warranty() {
        let a = parse(&["history-share", "show", "w"]);
        assert!(matches!(a.mode, Mode::Show(ShowSection::Warranty)));
    }

    #[test]
    fn show_c_maps_to_conditions() {
        let a = parse(&["history-share", "show", "c"]);
        assert!(matches!(a.mode, Mode::Show(ShowSection::Conditions)));
    }

    #[test]
    fn show_requires_a_section() {
        // Bare `show` (no `w`/`c`) is a usage error.
        let err = try_parse(&["history-share", "show"]).unwrap_err();
        assert!(matches!(
            err.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        ));
    }

    #[test]
    fn show_rejects_unknown_section() {
        let err = try_parse(&["history-share", "show", "x"]).unwrap_err();
        assert!(matches!(err.kind(), clap::error::ErrorKind::InvalidValue));
    }

    #[test]
    fn verbose_count_caps_at_two() {
        // -d -> 1 (verbose), -dd -> 2 (debug), -ddd still 2 (capped)
        assert_eq!(parse(&["history-share", "-d"]).verbosity, 1);
        assert_eq!(parse(&["history-share", "-dd"]).verbosity, 2);
        assert_eq!(parse(&["history-share", "-ddd"]).verbosity, 2);
    }

    #[test]
    fn quiet_sets_verbosity_negative_one() {
        assert_eq!(parse(&["history-share", "-q"]).verbosity, -1);
        assert_eq!(parse(&["history-share", "--quiet"]).verbosity, -1);
    }

    #[test]
    fn quiet_conflicts_with_verbose() {
        let err = try_parse(&["history-share", "-q", "-d"]).unwrap_err();
        assert!(matches!(
            err.kind(),
            clap::error::ErrorKind::ArgumentConflict
        ));
    }

    #[test]
    fn color_flag_parses_three_values() {
        assert!(matches!(
            parse(&["history-share", "--color", "always"]).color,
            ColorMode::Always
        ));
        assert!(matches!(
            parse(&["history-share", "--color", "never"]).color,
            ColorMode::Never
        ));
        assert!(matches!(
            parse(&["history-share", "--color", "auto"]).color,
            ColorMode::Auto
        ));
    }

    #[test]
    fn no_color_overrides_color_auto() {
        let a = parse(&["history-share", "--no-color"]);
        assert!(matches!(a.color, ColorMode::Never));
    }

    #[test]
    fn no_color_wins_over_color_always() {
        // explicit --no-color trumps --color=always
        let a = parse(&["history-share", "--color", "always", "--no-color"]);
        assert!(matches!(a.color, ColorMode::Never));
    }

    #[test]
    fn color_rejects_unknown_value() {
        let err = try_parse(&["history-share", "--color", "puce"]).unwrap_err();
        assert!(matches!(err.kind(), clap::error::ErrorKind::InvalidValue));
    }

    #[test]
    fn dry_run_short_and_long() {
        assert!(parse(&["history-share", "-n"]).dry_run);
        assert!(parse(&["history-share", "--dry-run"]).dry_run);
    }

    #[test]
    fn no_input_and_yes_are_equivalent() {
        assert!(parse(&["history-share", "--no-input"]).no_input);
        assert!(parse(&["history-share", "--yes"]).no_input);
        assert!(parse(&["history-share", "-y"]).no_input);
    }

    #[test]
    fn since_window_parses_durations_and_last_run() {
        assert_eq!(
            parse(&["history-share", "--since", "1d"]).since_window,
            SinceWindow::Within(86_400)
        );
        assert_eq!(
            parse(&["history-share", "--since", "2d"]).since_window,
            SinceWindow::Within(2 * 86_400)
        );
        assert_eq!(
            parse(&["history-share", "--since", "1w"]).since_window,
            SinceWindow::Within(604_800)
        );
        assert_eq!(
            parse(&["history-share", "--since", "12h"]).since_window,
            SinceWindow::Within(12 * 3_600)
        );
        assert_eq!(
            parse(&["history-share", "--since", "last-run"]).since_window,
            SinceWindow::LastRun
        );
    }

    #[test]
    fn since_rejects_unknown_window() {
        let err = try_parse(&["history-share", "--since", "forever"]).unwrap_err();
        assert!(matches!(
            err.kind(),
            clap::error::ErrorKind::ValueValidation
        ));
    }

    #[test]
    fn post_state_parses_three_values() {
        assert_eq!(
            parse(&["history-share", "--post-state", "published"]).post_state,
            Some(PostState::Published)
        );
        assert_eq!(
            parse(&["history-share", "--post-state", "draft"]).post_state,
            Some(PostState::Draft)
        );
        assert_eq!(
            parse(&["history-share", "--post-state", "queue"]).post_state,
            Some(PostState::Queue)
        );
    }

    #[test]
    fn post_state_rejects_unknown() {
        let err = try_parse(&["history-share", "--post-state", "scrolled"]).unwrap_err();
        assert!(matches!(err.kind(), clap::error::ErrorKind::InvalidValue));
    }

    #[test]
    fn publish_on_passes_through_as_string() {
        // The 24 Aug 1989 release date of Dragon Warrior in North America.
        let a = parse(&["history-share", "--publish-on", "1989-08-24T00:00:00Z"]);
        assert_eq!(a.publish_on.as_deref(), Some("1989-08-24T00:00:00Z"));
    }

    #[test]
    fn publish_on_accepts_offset_and_fractional_seconds() {
        let a = parse(&[
            "history-share",
            "--publish-on",
            "2026-06-01T12:30:45.123+01:00",
        ]);
        assert_eq!(
            a.publish_on.as_deref(),
            Some("2026-06-01T12:30:45.123+01:00")
        );
    }

    #[test]
    fn publish_on_rejects_obvious_garbage() {
        // No `T`, no timezone. Tumblr would 400 but we catch it earlier.
        let err = try_parse(&["history-share", "--publish-on", "yesterday"]).unwrap_err();
        assert!(matches!(
            err.kind(),
            clap::error::ErrorKind::ValueValidation
        ));
    }

    #[test]
    fn publish_on_rejects_missing_timezone() {
        let err = try_parse(&["history-share", "--publish-on", "2026-06-01T12:00:00"]).unwrap_err();
        assert!(matches!(
            err.kind(),
            clap::error::ErrorKind::ValueValidation
        ));
    }

    #[test]
    fn batch_parses_usize() {
        assert_eq!(parse(&["history-share", "--batch", "7"]).batch, 7);
        assert_eq!(parse(&["history-share", "--batch", "0"]).batch, 0);
    }

    #[test]
    fn batch_rejects_negative() {
        // clap reports negative as UnknownArgument (it parses `-3` as a short
        // flag attempt) rather than ValueValidation; either is "this is not
        // a usize", which is what we want.
        let err = try_parse(&["history-share", "--batch", "-3"]).unwrap_err();
        let kind = err.kind();
        assert!(
            matches!(
                kind,
                clap::error::ErrorKind::ValueValidation
                    | clap::error::ErrorKind::UnknownArgument
                    | clap::error::ErrorKind::InvalidValue
            ),
            "unexpected error kind: {kind:?}"
        );
    }

    #[test]
    fn config_path_overrides_default() {
        let a = parse(&["history-share", "--config", "/charlock/config.toml"]);
        assert_eq!(a.config_path, PathBuf::from("/charlock/config.toml"));
    }

    #[test]
    fn config_short_alias() {
        let a = parse(&["history-share", "-c", "/tantegel/cfg.toml"]);
        assert_eq!(a.config_path, PathBuf::from("/tantegel/cfg.toml"));
    }

    #[test]
    fn config_is_global_across_subcommands() {
        // `--config` is declared with `.global(true)` so it works after the
        // subcommand name too.
        let a = parse(&["history-share", "init", "-c", "/garinham/cfg.toml"]);
        assert_eq!(a.config_path, PathBuf::from("/garinham/cfg.toml"));
        assert!(matches!(a.mode, Mode::Init { .. }));
    }

    #[test]
    fn profile_override_is_share_only() {
        let a = parse(&["history-share", "--profile", "/wing/of/wyvern"]);
        assert_eq!(a.profile, Some(PathBuf::from("/wing/of/wyvern")));
    }

    #[test]
    fn json_flag_is_global() {
        // works both bare and after a subcommand
        assert!(parse(&["history-share", "--json"]).json);
        assert!(parse(&["history-share", "path", "--json"]).json);
    }

    #[test]
    fn unknown_flag_errors() {
        let err = try_parse(&["history-share", "--magic-key"]).unwrap_err();
        assert!(matches!(
            err.kind(),
            clap::error::ErrorKind::UnknownArgument
        ));
    }

    #[test]
    fn unknown_token_is_rejected() {
        // clap distinguishes UnknownArgument (for unknown subcmds) from
        // InvalidSubcommand depending on context -- accept either.
        let err = try_parse(&["history-share", "summon"]).unwrap_err();
        let kind = err.kind();
        assert!(
            matches!(
                kind,
                clap::error::ErrorKind::UnknownArgument | clap::error::ErrorKind::InvalidSubcommand
            ),
            "unexpected error kind: {kind:?}"
        );
    }
}
