//! Shared ANSI SGR palette. Fixed six-color set; resist adding more.
//!
//! Constants are SGR parameter strings (e.g. `"1;31"`), to be wrapped in
//! `\x1b[...m` at use sites. Most callers go through [`Output::paint`], which
//! gates on the `--color` flag. Text fed to clap's help renderer (the help
//! epilogue) is exempt; clap strips ANSI itself when color is off, so
//! emitting unconditional codes there is correct.

pub(crate) const BOLD_RED: &str = "1;31";
pub(crate) const BOLD_GREEN: &str = "1;32";
pub(crate) const YELLOW: &str = "33";
pub(crate) const CYAN: &str = "36";
pub(crate) const DIM: &str = "2";
pub(crate) const BOLD: &str = "1";

/// SGR reset (closes any open style).
pub(crate) const RESET: &str = "\x1b[0m";
