//! Entry point. Dispatches to subcommand handlers in [`commands`].

mod cli;
mod commands;
mod config;
mod oauth;

use std::process::ExitCode;

use cli::args::{Args, Mode};
use cli::error::AppError;
use cli::output::Output;

fn main() -> ExitCode {
    let args = cli::args::parse_args();
    let out = Output::new(args.verbosity, args.color, args.json);

    match run(&args, &out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            out.error(&e.message);
            for h in &e.hints {
                out.hint(h);
            }
            ExitCode::from(e.code)
        }
    }
}

fn run(args: &Args, out: &Output) -> Result<(), AppError> {
    match args.mode {
        Mode::Show(section) => commands::show::run(args, section, out),
        Mode::Init { force } => commands::init::run(args, force, out),
        Mode::Path => commands::path::run(args, out),
        Mode::Auth {
            port,
            no_browser,
            force_login,
        } => commands::auth::run(args, port, no_browser, force_login, out),
        Mode::Share => commands::share::run(args, out),
    }
}
