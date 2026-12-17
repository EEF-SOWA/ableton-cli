//! The root command line, bootstrap and shared command flow, as in
//! `app_factory.py`, `bootstrap.py` and `runtime.py`.

use std::fs::OpenOptions;
use std::process::ExitCode;

use serde_json::{Value, json};

use crate::cli_surface;
use crate::client::AbletonClient;
use crate::command_registry;
use crate::commands::{self, Executed};
use crate::compact::{self, LARGE_ARRAY_THRESHOLD};
use crate::config::{self, Overrides, Settings};
use crate::errors::{AppError, Stop};
use crate::output::{self, OutputMode};
use crate::platform_paths::PlatformPaths;
use crate::plugins;
use crate::pystr::{self, IntParse};

/// `__version__` in `src/ableton_cli/__init__.py`.
pub const VERSION: &str = "0.6.0";

pub struct Runtime {
    pub settings: Settings,
    pub platform_paths: PlatformPaths,
    pub output: OutputMode,
    pub quiet: bool,
    pub read_only: bool,
    pub require_confirmation: bool,
    pub confirm_destructive: bool,
    pub plan: bool,
    pub dry_run: bool,
    pub compact: bool,
    pub headless: bool,
    pub record_path: Option<String>,
    pub replay_path: Option<String>,
    pub plugins_enabled: bool,
}

impl Runtime {
    pub fn client(&self) -> Result<AbletonClient, AppError> {
        AbletonClient::new(
            self.settings.clone(),
            self.record_path.as_deref(),
            self.replay_path.as_deref(),
            self.read_only,
        )
    }
}

/// The root options that come before the command name.
struct Root {
    overrides: Overrides,
    output: OutputMode,
    config: Option<String>,
    record_path: Option<String>,
    replay_path: Option<String>,
    quiet: bool,
    read_only: bool,
    require_confirmation: bool,
    yes: bool,
    plan: bool,
    dry_run: bool,
    compact: bool,
    headless: bool,
    version: bool,
    help: bool,
    install_completion: bool,
    show_completion: bool,
    /// The shell named after `--install-completion`/`--show-completion`.
    completion_shell: Option<String>,
}

impl Root {
    fn set_option(&mut self, name: &str, value: &str) -> Result<(), String> {
        match name {
            "--host" => self.overrides.host = Some(value.to_string()),
            "--port" => self.overrides.port = Some(cli_int(name, value)?),
            "--timeout-ms" => self.overrides.timeout_ms = Some(cli_int(name, value)?),
            "--protocol-version" => self.overrides.protocol_version = Some(cli_int(name, value)?),
            "--auth-token" => self.overrides.auth_token = Some(value.to_string()),
            "--log-file" => self.overrides.log_file = Some(value.to_string()),
            "--config" => self.config = Some(value.to_string()),
            "--record" => self.record_path = Some(value.to_string()),
            "--replay" => self.replay_path = Some(value.to_string()),
            "--output" => {
                self.output = match value.to_ascii_lowercase().as_str() {
                    "human" => OutputMode::Human,
                    "json" => OutputMode::Json,
                    _ => {
                        return Err(format!(
                            "Invalid value for '--output': '{value}' is not one of 'human', 'json'."
                        ));
                    }
                }
            }
            _ => return Err(format!("No such option: {name}")),
        }
        Ok(())
    }
}

/// An integer option value; anything the original would reject as a usage error is reported cleanly.
fn cli_int(opt_name: &str, value: &str) -> Result<i64, String> {
    match pystr::parse_int(value) {
        IntParse::Value(number) => Ok(number),
        IntParse::Invalid | IntParse::Unsupported => Err(format!(
            "Invalid value for '{opt_name}': '{value}' is not a valid integer."
        )),
    }
}

fn fallback_internal_error() -> AppError {
    AppError::with_code(
        "INTERNAL_ERROR",
        "Unexpected internal error",
        Some("Run with --verbose and check stderr/log-file for details.".to_string()),
        crate::errors::ExitCode::InternalError,
        None,
    )
}

/// Runs `args` (argv without the program name) natively in Rust.
pub fn run(args: &[String]) -> ExitCode {
    let root_node = &cli_surface::surface().root;
    if args.is_empty() {
        cli_surface::print_help(root_node);
        return ExitCode::from(2);
    }
    let (root, rest) = match parse_root(args) {
        Ok(parsed) => parsed,
        Err(msg) => return cli_surface::emit_rich_error(root_node, &msg),
    };
    if root.help {
        cli_surface::print_help(root_node);
        return ExitCode::SUCCESS;
    }
    if root.version {
        crate::output::outln!("{VERSION}");
        return ExitCode::SUCCESS;
    }
    if root.install_completion || root.show_completion {
        return cli_surface::handle_completion(
            root.install_completion,
            root.show_completion,
            root.completion_shell.as_deref(),
        );
    }
    let Some((name, command_args)) = rest.split_first() else {
        cli_surface::print_help(root_node);
        return ExitCode::from(2);
    };
    let command = commands::parse(name, command_args).or_else(|| {
        let pos = command_args.iter().position(|a| a == "--")?;
        // `--x` stays rejected: once `--` is stripped a native parser could read it as an option.
        if command_args[pos + 1..].iter().any(|a| a.starts_with("--")) {
            return None;
        }
        if command_args[pos + 1..].iter().any(|a| a.starts_with('-')) {
            crate::remote::allow_dash_text(true);
        }
        let mut stripped = Vec::with_capacity(command_args.len() - 1);
        stripped.extend_from_slice(&command_args[..pos]);
        stripped.extend_from_slice(&command_args[pos + 1..]);
        commands::parse(name, &stripped)
    });
    let Some(command) = command else {
        return cli_surface::handle_command(rest);
    };
    let output = root.output;
    match bootstrap(root) {
        Ok(runtime) => commands::execute(&command, &runtime).unwrap_or_else(|| {
            report_error(
                "dispatch",
                Value::Object(Default::default()),
                &fallback_internal_error(),
                output,
            )
        }),
        Err(Stop::Error(error)) => report_error(
            "bootstrap",
            Value::Object(Default::default()),
            &error,
            output,
        ),
        Err(Stop::Fallback) => report_error(
            "bootstrap",
            Value::Object(Default::default()),
            &fallback_internal_error(),
            output,
        ),
    }
}

fn parse_root(args: &[String]) -> Result<(Root, &[String]), String> {
    let mut root = Root {
        overrides: Overrides::default(),
        output: OutputMode::Human,
        config: None,
        record_path: None,
        replay_path: None,
        quiet: false,
        read_only: false,
        require_confirmation: false,
        yes: false,
        plan: false,
        dry_run: false,
        compact: false,
        headless: false,
        version: false,
        help: false,
        install_completion: false,
        show_completion: false,
        completion_shell: None,
    };
    // Typer's completion options take a shell name instead of detecting one.
    let shell_choice =
        std::env::var("_TYPER_COMPLETE_TEST_DISABLE_SHELL_DETECTION").is_ok_and(|v| !v.is_empty());
    let mut invalid_choice = None;
    let mut index = 0;
    while let Some(arg) = args
        .get(index)
        .filter(|arg| arg.starts_with('-') && arg.len() > 1)
    {
        index += 1;
        if arg == "--" {
            break;
        }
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
            ("--plan", None) => root.plan = true,
            ("--dry-run", None) => root.dry_run = true,
            ("--compact", None) => root.compact = true,
            ("--headless", None) => root.headless = true,
            ("--version", None) => root.version = true,
            ("--help", None) => root.help = true,
            ("--install-completion" | "--show-completion", _) if shell_choice => {
                let value = match inline_value {
                    Some(value) => value,
                    None => {
                        let Some(value) = args.get(index) else {
                            return Err(format!("Option '{name}' requires an argument."));
                        };
                        index += 1;
                        value
                    }
                };
                if name == "--install-completion" {
                    root.install_completion = true;
                } else {
                    root.show_completion = true;
                }
                // Click converts choices after parsing, so a later usage error wins.
                if !cli_surface::COMPLETION_SHELLS.contains(&value) {
                    invalid_choice.get_or_insert(format!(
                        "Invalid value for '{name}': {} is not one of {}.",
                        pystr::repr_str(value),
                        cli_surface::COMPLETION_SHELLS
                            .map(|s| format!("'{s}'"))
                            .join(", ")
                    ));
                }
                root.completion_shell = Some(value.to_string());
            }
            ("--install-completion", None) => root.install_completion = true,
            ("--show-completion", None) => root.show_completion = true,
            (
                "--host" | "--port" | "--timeout-ms" | "--protocol-version" | "--auth-token"
                | "--output" | "--log-file" | "--config" | "--record" | "--replay",
                _,
            ) => {
                let value = match inline_value {
                    Some(value) => value,
                    None => {
                        let Some(value) = args.get(index) else {
                            return Err(format!("Option '{name}' requires an argument."));
                        };
                        index += 1;
                        value
                    }
                };
                root.set_option(name, value)?;
            }
            _ => return Err(format!("No such option: {name}")),
        }
    }
    // `--help` and `--version` are eager, so they run before Click converts the choice.
    if let Some(message) = invalid_choice.filter(|_| !root.help && !root.version) {
        return Err(message);
    }
    Ok((root, &args[index..]))
}

fn parse_headless_env_value(raw: Option<&str>) -> Result<bool, Stop> {
    let Some(raw) = raw else {
        return Ok(false);
    };
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() || matches!(normalized.as_str(), "0" | "false" | "no" | "off") {
        return Ok(false);
    }
    if matches!(normalized.as_str(), "1" | "true" | "yes" | "on") {
        return Ok(true);
    }
    Err(AppError::config_invalid(
        format!("Invalid boolean for 'ABLETON_CLI_HEADLESS': {raw}"),
        "Use true/false or 1/0.",
    )
    .into())
}

fn bootstrap(root: Root) -> Result<Runtime, Stop> {
    let plugins_enabled = plugins::plugins_enabled()?;
    let env_headless =
        parse_headless_env_value(std::env::var("ABLETON_CLI_HEADLESS").ok().as_deref())?;
    let settings = config::resolve_settings(root.overrides, root.config.as_deref())?;
    let platform_paths = PlatformPaths::for_current_os()?;

    if let Some(log_path) = settings.log_file.as_deref().filter(|path| !path.is_empty()) {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .map_err(|_| Stop::Fallback)?;
    }

    Ok(Runtime {
        settings,
        platform_paths,
        output: root.output,
        quiet: root.quiet,
        read_only: root.read_only,
        require_confirmation: root.require_confirmation,
        confirm_destructive: root.yes,
        plan: root.plan,
        dry_run: root.dry_run,
        compact: root.compact,
        headless: root.headless || env_headless,
        record_path: root.record_path,
        replay_path: root.replay_path,
        plugins_enabled,
    })
}

fn build_command_plan(
    command: &str,
    args: &Value,
    dry_run: bool,
) -> Result<serde_json::Map<String, Value>, Stop> {
    let spec = command_registry::descriptor_for(command).ok_or(Stop::Fallback)?;
    Ok(output::object(json!({
        "command": command,
        "remote_command": spec.remote_command,
        "args": args,
        "side_effect": spec.side_effect.to_contract_metadata(),
        "requires_confirmation": spec.side_effect.requires_confirmation,
        "dry_run": dry_run,
        "will_dispatch": false,
    })))
}

fn enforce_destructive_confirmation(
    runtime: &Runtime,
    command: &str,
    args: &Value,
) -> Result<(), Stop> {
    if !runtime.require_confirmation
        || runtime.confirm_destructive
        || args.get("yes") == Some(&Value::Bool(true))
        || args.get("dry_run") == Some(&Value::Bool(true))
    {
        return Ok(());
    }
    let spec = command_registry::descriptor_for(command).ok_or(Stop::Fallback)?;
    if !spec.side_effect.requires_confirmation {
        return Ok(());
    }
    Err(AppError::confirmation_required(
        command,
        spec.remote_command,
        spec.side_effect.to_contract_metadata(),
    )
    .into())
}

fn report_error(command: &str, args: Value, error: &AppError, output: OutputMode) -> ExitCode {
    match output {
        OutputMode::Json => output::emit_json(&output::error_payload(command, args, error)),
        OutputMode::Human => output::emit_human_error(error),
    }
    ExitCode::from(error.exit_code as u8)
}

/// Runs one command under the shared envelope, plan, confirmation, and compact rules
/// (`execute_command` in `src/ableton_cli/runtime.py`), supporting separate raw `args` (reported
/// on errors) and `resolved_args` (reported on success, `--plan`, and `--dry-run`).
pub fn execute_command_resolved(
    runtime: &Runtime,
    command: &str,
    raw_args: Value,
    resolve_args: impl FnOnce() -> Result<Value, Stop>,
    action: impl FnOnce(&Value) -> Result<Executed, Stop>,
) -> Option<ExitCode> {
    let payload_args = match resolve_args() {
        Ok(value) => value,
        Err(Stop::Error(error)) => {
            return Some(report_error(command, raw_args, &error, runtime.output));
        }
        Err(Stop::Fallback) => {
            return Some(report_error(
                command,
                raw_args,
                &fallback_internal_error(),
                runtime.output,
            ));
        }
    };

    if runtime.plan || runtime.dry_run {
        let plan_result = match build_command_plan(command, &payload_args, runtime.dry_run) {
            Ok(plan) => plan,
            Err(Stop::Error(error)) => {
                return Some(report_error(command, raw_args, &error, runtime.output));
            }
            Err(Stop::Fallback) => {
                return Some(report_error(
                    command,
                    raw_args,
                    &fallback_internal_error(),
                    runtime.output,
                ));
            }
        };
        match runtime.output {
            OutputMode::Json => {
                let payload =
                    output::success_payload(command, payload_args, Value::Object(plan_result));
                output::emit_json(&payload);
            }
            OutputMode::Human => {
                output::emit_human_result(command, &plan_result, runtime.quiet);
            }
        }
        return Some(ExitCode::SUCCESS);
    }

    if let Err(stop) = enforce_destructive_confirmation(runtime, command, &payload_args) {
        return match stop {
            Stop::Error(error) => Some(report_error(command, raw_args, &error, runtime.output)),
            Stop::Fallback => Some(report_error(
                command,
                raw_args,
                &fallback_internal_error(),
                runtime.output,
            )),
        };
    }

    match action(&payload_args) {
        Ok(done) => {
            match (runtime.output, done.human) {
                (OutputMode::Json, _) => {
                    let mut payload =
                        output::success_payload(command, payload_args, Value::Object(done.result));
                    if runtime.compact {
                        payload = compact::compact_payload(payload, LARGE_ARRAY_THRESHOLD);
                    }
                    output::emit_json(&payload);
                }
                (OutputMode::Human, Some(text)) if !runtime.quiet => {
                    crate::output::outln!("{text}")
                }
                (OutputMode::Human, _) => {
                    output::emit_human_result(command, &done.result, runtime.quiet);
                }
            }
            Some(ExitCode::SUCCESS)
        }
        Err(Stop::Error(error)) => Some(report_error(command, raw_args, &error, runtime.output)),
        Err(Stop::Fallback) => Some(report_error(
            command,
            raw_args,
            &fallback_internal_error(),
            runtime.output,
        )),
    }
}

/// Runs one command under the shared envelope, plan, confirmation, and compact rules
/// (`execute_command` in `src/ableton_cli/runtime.py`).
pub fn execute_command(
    runtime: &Runtime,
    command: &str,
    args: Value,
    action: impl FnOnce() -> Result<Executed, Stop>,
) -> Option<ExitCode> {
    let raw = args.clone();
    execute_command_resolved(runtime, command, raw, move || Ok(args), move |_| action())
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
        let args =
            words("--output JSON --port=9000 --verbose --plan --dry-run config show --version");
        let (root, rest) = parse_root(&args).unwrap();
        assert!(root.output == OutputMode::Json);
        assert_eq!(root.overrides.port, Some(9000));
        assert!(root.plan);
        assert!(root.dry_run);
        assert!(!root.version);
        assert_eq!(rest, ["config", "show", "--version"]);
    }

    #[test]
    fn mcp_double_dash_with_safe_positionals_parses_natively() {
        let args = words("--output json --require-confirmation tracks list --");
        let (_, rest) = parse_root(&args).unwrap();
        let (name, cmd_args) = rest.split_first().unwrap();
        assert!(commands::parse(name, cmd_args).is_none());
        let pos = cmd_args.iter().position(|a| a == "--").unwrap();
        assert!(!cmd_args[pos + 1..].iter().any(|a| a.starts_with('-')));
        let stripped: Vec<String> = cmd_args.iter().filter(|a| *a != "--").cloned().collect();
        assert!(commands::parse(name, &stripped).is_some());
    }

    #[test]
    fn mcp_double_dash_accepts_a_dash_prefixed_name() {
        let parse = |line: &str| {
            let args = words(line);
            let pos = args.iter().position(|a| a == "--").unwrap();
            if !args[pos + 1..].iter().any(|a| a.starts_with("--")) {
                crate::remote::allow_dash_text(true);
            }
            let stripped: Vec<String> = args.iter().filter(|a| *a != "--").cloned().collect();
            let parsed = commands::parse("scenes", &stripped).is_some();
            crate::remote::allow_dash_text(false);
            parsed
        };
        assert!(parse("name set -- 0 -Intro"));
        assert!(!commands::parse("scenes", &words("name set 0 -Intro")).is_some());
    }

    #[test]
    fn unknown_or_invalid_root_options_return_errors() {
        assert!(parse_root(&words("--help")).unwrap().0.help);
        for line in [
            "--port abc config show",
            "--output yaml config show",
            "--verbose=1 config show",
            "--host",
            "-q",
        ] {
            assert!(parse_root(&words(line)).is_err(), "{line}");
        }
    }

    #[test]
    fn headless_flag_and_env_parsing() {
        let args = words("--headless live-set hide");
        let (root, rest) = parse_root(&args).unwrap();
        assert!(root.headless);
        assert_eq!(rest, ["live-set", "hide"]);

        assert!(!parse_headless_env_value(None).ok().unwrap());
        assert!(!parse_headless_env_value(Some("")).ok().unwrap());
        assert!(!parse_headless_env_value(Some("false")).ok().unwrap());
        assert!(!parse_headless_env_value(Some("0")).ok().unwrap());
        assert!(parse_headless_env_value(Some("1")).ok().unwrap());
        assert!(parse_headless_env_value(Some("TRUE")).ok().unwrap());
        assert!(parse_headless_env_value(Some("yes")).ok().unwrap());
        assert!(parse_headless_env_value(Some("maybe")).is_err());
    }
}
