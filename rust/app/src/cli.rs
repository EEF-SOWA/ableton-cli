use std::ffi::OsString;

use clap::{Arg, ArgAction, Command, value_parser};

/// The command `units::dispatch` gets when argv names no subcommand.
pub const ROOT: &str = "ableton-cli";

fn rest() -> Arg {
    Arg::new("args")
        .num_args(0..)
        .trailing_var_arg(true)
        .allow_hyphen_values(true)
        .value_parser(value_parser!(OsString))
}

/// Routes argv to a command. Anything this parser rejects runs the original, so it never
/// has to match every way the original accepts its arguments.
pub fn command() -> Command {
    Command::new(ROOT)
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true)
        .args_conflicts_with_subcommands(true)
        .arg(rest())
        .subcommand(Command::new("batch").disable_help_flag(true).arg(rest()))
        .subcommand(
            Command::new("completion")
                .disable_help_flag(true)
                .arg(rest()),
        )
        .subcommand(
            Command::new("config")
                .disable_help_flag(true)
                .arg(Arg::new("dry-run").long("dry-run").action(ArgAction::Count))
                .arg(rest()),
        )
        .subcommand(Command::new("doctor").disable_help_flag(true).arg(rest()))
        .subcommand(
            Command::new("install-skill")
                .disable_help_flag(true)
                .arg(Arg::new("target").long("target").action(ArgAction::Count))
                .arg(Arg::new("yes").long("yes").action(ArgAction::Count))
                .arg(rest()),
        )
        .subcommand(
            Command::new("live-dialog")
                .disable_help_flag(true)
                .arg(rest()),
        )
        .subcommand(Command::new("plugins").disable_help_flag(true).arg(rest()))
        .subcommand(
            Command::new("remix")
                .disable_help_flag(true)
                .arg(Arg::new("project").long("project").action(ArgAction::Count))
                .arg(
                    Arg::new("rights-status")
                        .long("rights-status")
                        .action(ArgAction::Count),
                )
                .arg(Arg::new("source").long("source").action(ArgAction::Count))
                .arg(rest()),
        )
        .subcommand(
            Command::new("shortcuts")
                .disable_help_flag(true)
                .arg(Arg::new("limit").long("limit").action(ArgAction::Count))
                .arg(Arg::new("query").long("query").action(ArgAction::Count))
                .arg(Arg::new("section").long("section").action(ArgAction::Count))
                .arg(rest()),
        )
}
