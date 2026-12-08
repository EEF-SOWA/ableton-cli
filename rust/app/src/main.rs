mod cli;
mod commands;
mod config;
mod errors;
mod original;
mod output;
mod pystr;
mod runtime;
mod shortcuts;
mod units;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    original::report_fallbacks();
    let argv: Vec<OsString> = std::env::args_os().collect();
    let utf8_args: Option<Vec<String>> = argv[1..]
        .iter()
        .map(|arg| arg.to_str().map(str::to_string))
        .collect();
    if let Some(code) = utf8_args.as_deref().and_then(runtime::run) {
        return code;
    }
    if let Ok(matches) = cli::command().try_get_matches_from(&argv) {
        let (command, sub) = matches.subcommand().unwrap_or((cli::ROOT, &matches));
        if let Some(code) = units::dispatch(command, sub) {
            return code;
        }
    }
    original::run(&argv[1..])
}
