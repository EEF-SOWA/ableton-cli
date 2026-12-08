//! The root command line, bootstrap and shared command flow, as in
//! `app_factory.py`, `bootstrap.py` and `runtime.py`.

use std::process::ExitCode;

use serde_json::Value;

use crate::commands::{self, Executed};
use crate::config::{self, Overrides, Settings};
use crate::errors::{AppError, Stop};
use crate::output::{self, OutputMode};
use crate::pystr::{self, IntParse};

/// `__version__` in `src/ableton_cli/__init__.py`.
const VERSION: &str = "0.6.0";

/// `RUST_ANYTHING_UNIT_CORE=original` sends every route of this port back to the original.
const KILL_SWITCH: &str = "RUST_ANYTHING_UNIT_CORE";

pub struct Runtime {
    pub settings: Settings,
    pub output: OutputMode,
    pub quiet: bool,
    pub read_only: bool,
    pub compact: bool,
}

/// The root options that come before the command name.
struct Root {
    overrides: Overrides,
    output: OutputMode,
    config: Option<String>,
    quiet: bool,
    read_only: bool,
    require_confirmation: bool,
    yes: bool,
    compact: bool,
    version: bool,
}

impl Root {
    fn set_option(&mut self, name: &str, value: &str) -> Option<()> {
        match name {
            "--host" => self.overrides.host = Some(value.to_string()),
            "--port" => self.overrides.port = Some(cli_int(value)?),
            "--timeout-ms" => self.overrides.timeout_ms = Some(cli_int(value)?),
            "--protocol-version" => self.overrides.protocol_version = Some(cli_int(value)?),
            "--auth-token" => self.overrides.auth_token = Some(value.to_string()),
            "--log-file" => self.overrides.log_file = Some(value.to_string()),
            "--config" => self.config = Some(value.to_string()),
            "--output" => {
                self.output = match value.to_ascii_lowercase().as_str() {
                    "human" => OutputMode::Human,
                    "json" => OutputMode::Json,
                    _ => return None,
                }
            }
            // `--record` and `--replay` only reach the Ableton client, which these routes never open.
            _ => {}
        }
        Some(())
    }
}

/// An integer option value; anything the original would reject as a usage error stays with it.
fn cli_int(value: &str) -> Option<i64> {
    match pystr::parse_int(value) {
        IntParse::Value(number) => Some(number),
        IntParse::Invalid | IntParse::Unsupported => None,
    }
}

/// Runs `args` (argv without the program name) when this port covers them. `None` means the
/// original must run them.
pub fn run(args: &[String]) -> Option<ExitCode> {
    if std::env::var(KILL_SWITCH).is_ok_and(|value| value == "original") {
        return None;
    }
    let (root, rest) = parse_root(args)?;
    if root.version {
        println!("{VERSION}");
        return Some(ExitCode::SUCCESS);
    }
    let (name, command_args) = rest.split_first()?;
    let command = commands::parse(name, command_args)?;
    // The confirmation rule comes from the original's command table, which is not ported.
    if root.require_confirmation && !root.yes && command.writes() {
        return None;
    }
    let output = root.output;
    match bootstrap(root) {
        Ok(runtime) => commands::execute(&command, &runtime),
        Err(Stop::Error(error)) => Some(report_error(
            "bootstrap",
            Value::Object(Default::default()),
            &error,
            output,
        )),
        Err(Stop::Fallback) => None,
    }
}

fn parse_root(args: &[String]) -> Option<(Root, &[String])> {
    let mut root = Root {
        overrides: Overrides::default(),
        output: OutputMode::Human,
        config: None,
        quiet: false,
        read_only: false,
        require_confirmation: false,
        yes: false,
        compact: false,
        version: false,
    };
    let mut index = 0;
    while let Some(arg) = args
        .get(index)
        .filter(|arg| arg.starts_with('-') && arg.len() > 1)
    {
        index += 1;
        let (name, inline_value) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (arg.as_str(), None),
        };
        match (name, inline_value) {
            ("--verbose" | "--no-color", None) => {}
            ("--quiet", None) => root.quiet = true,
            ("--read-only", None) => root.read_only = true,
            ("--require-confirmation", None) => root.require_confirmation = true,
            ("--yes", None) => root.yes = true,
            ("--compact", None) => root.compact = true,
            ("--version", None) => root.version = true,
            (
                "--host" | "--port" | "--timeout-ms" | "--protocol-version" | "--auth-token"
                | "--output" | "--log-file" | "--config" | "--record" | "--replay",
                _,
            ) => {
                let value = match inline_value {
                    Some(value) => value,
                    None => {
                        let value = args.get(index)?;
                        index += 1;
                        value
                    }
                };
                root.set_option(name, value)?;
            }
            // `--plan` and `--dry-run` need the original's command table; the rest is not an option.
            _ => return None,
        }
    }
    Some((root, &args[index..]))
}

fn bootstrap(root: Root) -> Result<Runtime, Stop> {
    let settings = config::resolve_settings(root.overrides, root.config.as_deref())?;
    // The original opens the log file at startup.
    if settings
        .log_file
        .as_deref()
        .is_some_and(|path| !path.is_empty())
    {
        return Err(Stop::Fallback);
    }
    Ok(Runtime {
        settings,
        output: root.output,
        quiet: root.quiet,
        read_only: root.read_only,
        compact: root.compact,
    })
}

fn report_error(command: &str, args: Value, error: &AppError, output: OutputMode) -> ExitCode {
    match output {
        OutputMode::Json => output::emit_json(&output::error_payload(command, args, error)),
        OutputMode::Human => output::emit_human_error(error),
    }
    ExitCode::from(error.exit_code as u8)
}

/// Runs one command under the shared envelope rules (`execute_command`).
pub fn execute_command(
    runtime: &Runtime,
    command: &str,
    args: Value,
    action: impl FnOnce() -> Result<Executed, Stop>,
) -> Option<ExitCode> {
    match action() {
        Ok(done) => {
            match (runtime.output, done.human) {
                (OutputMode::Json, _) => {
                    let payload =
                        output::success_payload(command, args, Value::Object(done.result));
                    output::emit_json(&payload);
                }
                (OutputMode::Human, Some(text)) if !runtime.quiet => println!("{text}"),
                (OutputMode::Human, _) => {
                    output::emit_human_result(command, &done.result, runtime.quiet);
                }
            }
            Some(ExitCode::SUCCESS)
        }
        Err(Stop::Error(error)) => Some(report_error(command, args, &error, runtime.output)),
        Err(Stop::Fallback) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn version_matches_the_original() {
        let init = include_str!("../../../src/ableton_cli/__init__.py");
        assert!(init.contains(&format!("__version__ = \"{VERSION}\"")));
    }

    #[test]
    fn root_options_stop_at_the_command_name() {
        let args = words("--output JSON --port=9000 --verbose config show --version");
        let (root, rest) = parse_root(&args).unwrap();
        assert!(root.output == OutputMode::Json);
        assert_eq!(root.overrides.port, Some(9000));
        assert!(!root.version);
        assert_eq!(rest, ["config", "show", "--version"]);
    }

    #[test]
    fn unknown_or_invalid_root_options_fall_back() {
        for line in [
            "--plan config show",
            "--dry-run config show",
            "--help",
            "--port abc config show",
            "--output yaml config show",
            "--verbose=1 config show",
            "--host",
            "-q",
        ] {
            assert!(parse_root(&words(line)).is_none(), "{line}");
        }
    }
}
