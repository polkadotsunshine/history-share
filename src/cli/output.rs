//! Output sink. Diagnostics -> stderr; result -> stdout via [`Output::data`].
//! Color honors `--color`, `--no-color`, `NO_COLOR`, `TERM=dumb`, TTY.

use std::env;
use std::fmt::Display;
use std::io::{self, IsTerminal};

use crate::cli::colors::{BOLD, BOLD_GREEN, BOLD_RED, CYAN, DIM, YELLOW};

#[derive(Copy, Clone, PartialEq)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

pub struct Output {
    verbosity: i8, // -1 quiet, 0 normal, 1 verbose, 2 debug
    color: bool,
    json: bool,
}

impl Output {
    pub fn new(verbosity: i8, mode: ColorMode, json: bool) -> Self {
        let color = match mode {
            ColorMode::Always => true,
            ColorMode::Never => false,
            ColorMode::Auto => supports_color(),
        };
        Self {
            verbosity,
            color,
            json,
        }
    }

    pub fn is_json(&self) -> bool {
        self.json
    }

    fn is_quiet(&self) -> bool {
        self.verbosity < 0
    }

    pub fn error(&self, msg: impl Display) {
        eprintln!("{} {msg}", self.paint("error:", BOLD_RED));
    }

    pub fn hint(&self, msg: impl Display) {
        if !self.is_quiet() {
            eprintln!("  {} {msg}", self.paint("hint:", CYAN));
        }
    }

    pub fn warn(&self, msg: impl Display) {
        if !self.is_quiet() {
            eprintln!("{} {msg}", self.paint("warning:", YELLOW));
        }
    }

    pub fn info(&self, msg: impl Display) {
        if !self.is_quiet() && !self.json {
            eprintln!("{msg}");
        }
    }

    pub fn success(&self, msg: impl Display) {
        if !self.is_quiet() && !self.json {
            eprintln!("{} {msg}", self.paint("+", BOLD_GREEN));
        }
    }

    pub fn verbose(&self, msg: impl Display) {
        if self.verbosity >= 1 {
            eprintln!("{} {msg}", self.paint("*", DIM));
        }
    }

    pub fn debug(&self, msg: impl Display) {
        if self.verbosity >= 2 {
            eprintln!("{} {msg}", self.paint("debug:", DIM));
        }
    }

    pub fn data(&self, msg: impl Display) {
        println!("{msg}");
    }

    pub fn path(&self, p: impl Display) -> String {
        self.paint(&p.to_string(), CYAN)
    }

    pub fn bold(&self, s: impl Display) -> String {
        self.paint(&s.to_string(), BOLD)
    }

    pub fn caution(&self, s: impl Display) -> String {
        self.paint(&s.to_string(), YELLOW)
    }

    pub fn good(&self, s: impl Display) -> String {
        self.paint(&s.to_string(), BOLD_GREEN)
    }

    pub fn danger(&self, s: impl Display) -> String {
        self.paint(&s.to_string(), BOLD_RED)
    }

    pub fn dim(&self, s: impl Display) -> String {
        self.paint(&s.to_string(), DIM)
    }

    fn paint(&self, text: &str, code: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
}

fn supports_color() -> bool {
    if env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if env::var("TERM").map(|t| t == "dumb").unwrap_or(false) {
        return false;
    }
    io::stderr().is_terminal()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paint_disabled_returns_plain() {
        let out = Output::new(0, ColorMode::Never, false);
        assert_eq!(out.paint("erdrick", BOLD_RED), "erdrick");
    }

    #[test]
    fn paint_enabled_wraps_in_ansi() {
        let out = Output::new(0, ColorMode::Always, false);
        assert_eq!(out.paint("erdrick", BOLD_RED), "\x1b[1;31merdrick\x1b[0m");
    }
}
