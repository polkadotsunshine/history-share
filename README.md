# history-share

Share your recent browser searches to Tumblr, with the ability to redact
sensitive info.

`history-share` reads your recent Firefox history, extracts search queries from
a list of recognised sites, redacts anything you tell it to, prompts you to
confirm each item, and posts the kept items with tags to a Tumblr blog.

---

## Install

Requires Rust (edition 2024) and a working SQLite/TLS build environment.

```sh
git clone <repo>
cd history-share
cargo install --path .
```

Or build without installing:

```sh
cargo build --release
./target/release/history-share --help
```

## Quickstart

```sh
history-share init                          # write a starter config
$EDITOR "$(history-share path)"             # fill in app creds + tumblr_blog
history-share auth                          # authorize with Tumblr (OAuth2)
history-share --dry-run                     # preview what would be posted
history-share                               # save as drafts (default)
history-share --post-state published        # publish live instead
```

Posting to Tumblr requires OAuth2. The one-time setup:

1. Register an app at <https://www.tumblr.com/oauth/apps>. Suggested values
   for the registration form:

   | Field                   | Value                              |
   | ----------------------- | ---------------------------------- |
   | Application Name        | `history-share`                    |
   | Application Website     | your blog URL, or this project's repo |
   | Application Description | `Shares my recent browser searches to my blog.` |
   | Default callback URL    | `http://localhost:8080/callback`   |
   | OAuth2 redirect URLs    | `http://localhost:8080/callback`   |

   The two callback URLs must match the `--port` you'll use (default 8080);
   the name, website, and description can be anything.
2. Copy the app's **consumer key** and **consumer secret** into the config as
   `tumblr_consumer_key` and `tumblr_consumer_secret`, and set `tumblr_blog`
   (e.g. `yourblog.tumblr.com`).
3. Run `history-share auth`. It opens Tumblr's consent page in your
   browser, captures the redirect on a local loopback server, and saves an
   access token (`tumblr_key`) plus a refresh token into the config. The
   refresh token lets later runs renew the access token automatically, so
   you normally only authorize once.

If port 8080 is taken, use `history-share auth --port N` (register the
matching `http://localhost:N/callback` on your app). Over SSH, forward the
port and run `history-share auth --no-browser` to print the URL instead.

## Subcommands

```
history-share              share your browser history (default)
history-share init [-f]    write a starter config template
history-share auth         authorize with Tumblr (OAuth2) and save a token
history-share path         print the resolved config path
history-share show w       print the GPL-3.0 warranty disclaimer
history-share show c       print the GPL-3.0 license conditions
```

## Usage

The default invocation (no subcommand) does the following:

1. Read recent Firefox history from `places.sqlite`. The default timeframe is 1
   day, capped by the last successful run (`last_used` in config), but this can
   be overwritten with `--since`. Use `--profile PATH` to point at a non-default
   profile dir or a `places.sqlite` file directly.
2. Extract search terms from baked-in URL patterns.
3. Redact spans matching your redact list (substring + fuzzy match); redacted
   spans appear as `[REDACTED]`.
4. Review in batches of 15 (configurable with `--batch N`, `0` puts every
   candidate in one batch). Each batch is shown as a numbered list with the
   current redactions applied; type Enter / `y` to confirm and keep the
   non-skipped items, `s N [M …]` to toggle the skip flag on one or more items,
   `r TEXT` to add TEXT to the redact list and re-redact, or `q` to quit.
   Non-TTY stdin (or `--no-input`) skips the prompt.
5. Post the kept items with tags on your Tumblr blog — saved as drafts by
   default, or published live / sent to the queue / scheduled per `--post-state`
   and `--publish-on`.
6. Record the run timestamp so the next invocation only sees newer history.
   Quitting early skips the bump so the same window is re-reviewed next run.

## Flags

```
-c, --config PATH       config file path
    --profile PATH      override Firefox profile lookup
-n, --dry-run           print, don't post
-y, --no-input, --yes   skip the interactive prompt (auto when non-TTY)
    --batch N           items per review batch (default 15; 0 = all)
    --since WHEN        history window: 1d (default) | 2d | 1w | 12h | last-run
    --post-state STATE  tumblr state: published | draft | queue
    --publish-on TIME   schedule for RFC 3339 timestamp (implies queue)
    --tag TAG           add an extra tumblr tag (repeatable)
    --json              emit JSON to stdout
-d, --verbose           verbose; repeat `-dd` for debug (prints search terms)
-q, --quiet             suppress non-error output
    --color WHEN        auto | always | never
    --no-color          equivalent to --color=never (NO_COLOR also honoured)
-h, --help              print help
-V, --version           print version
```

## Configuration

Default location is whichever of these env vars is set first (the same lookup
runs on every OS, but best practices should save these in different locations):

1. `$XDG_CONFIG_HOME/history-share/config.toml`
2. `$APPDATA/history-share/config.toml`
3. `$HOME/.config/history-share/config.toml`
4. `$USERPROFILE/.config/history-share/config.toml`

```toml
# unix-seconds timestamp of the last successful run; managed automatically
last_used = 0

# tumblr post state: "draft" (default), "published", or "queue"
# override per-run with --post-state, or schedule with --publish-on
post_state = "draft"

# default tumblr tags on every post; add more per-run with --tag
tags = ["history-share"]

# blog identifier, e.g. "yourblog.tumblr.com"
tumblr_blog = ""

# tumblr OAuth2 app credentials (the consumer key + secret)
# register an app at https://www.tumblr.com/oauth/apps to get these, and set
# its Default callback URL and an OAuth2 redirect URL to
# http://localhost:8080/callback
tumblr_consumer_key = ""
tumblr_consumer_secret = ""

# OAuth2 tokens -- DO NOT edit by hand; run `history-share auth` to fill these.
# tumblr_key is the access token used to post; the refresh token renews it.
tumblr_key = ""
tumblr_refresh_token = ""
tumblr_token_expires = 0

# substrings to redact from posted searches
redact = []
```

## Exit codes

```
0   success
2   usage (bad flags)
65  config malformed
66  required input missing (no config, no Firefox profile)
69  tumblr unavailable
74  filesystem error
```
