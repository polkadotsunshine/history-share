//! `history-share path`. Resolved from flags+env; doesn't check file existence.

use crate::cli::args::Args;
use crate::cli::error::AppError;
use crate::cli::json;
use crate::cli::output::Output;

pub fn run(args: &Args, out: &Output) -> Result<(), AppError> {
    let p = args.config_path.display().to_string();
    if out.is_json() {
        out.data(format!(r#"{{"path":{}}}"#, json::string(&p)));
    } else {
        out.data(p);
    }
    Ok(())
}
