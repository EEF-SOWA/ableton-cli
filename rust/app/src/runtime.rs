//! The root command line, bootstrap and shared command flow, as in
//! `app_factory.py`, `bootstrap.py` and `runtime.py`.

use std::fs::OpenOptions;
use std::process::ExitCode;

use serde_json::{Value, json};

use crate::cli_surface;
use crate::client::AbletonClient;
use crate::command_registry::{self, SideEffectKind};
use crate::commands::{self, Executed};
use crate::compact::{self, LARGE_ARRAY_THRESHOLD};
use crate::completion;
use crate::config::{self, Overrides, Settings};
use crate::errors::{AppError, Stop};
use crate::output::{self, OutputMode};
use crate::platform_paths::PlatformPaths;
use crate::plugins;
use crate::pystr::{self, IntParse};

/// `__version__` in `src/ableton_cli/__init__.py`; `Cargo.toml` is the one source in `rust/app`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const INSTALL_COMPLETION: &str = "--install-completion";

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
    if let Some(code) = completion::run_from_env() {
        return code;
    }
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
    if let Some(error) = read_only_completion_error(&root) {
        return report_error(
            INSTALL_COMPLETION,
            Value::Object(Default::default()),
            &error,
            root.output,
        );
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
    let command = parse_command(name, command_args);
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

/// Installing completion rewrites shell rc files before any command's read-only check runs.
fn read_only_completion_error(root: &Root) -> Option<AppError> {
    (root.read_only && root.install_completion)
        .then(|| AppError::read_only_violation(INSTALL_COMPLETION))
}

/// Parses a command; positionals after `--` may start with `-`, as in Click.
fn parse_command(name: &str, args: &[String]) -> Option<commands::Command> {
    commands::parse(name, args).or_else(|| {
        let pos = args.iter().position(|a| a == "--")?;
        let (before, after) = (&args[..pos], &args[pos + 1..]);
        // Parsers without `--` support get the tokens without it and would read this as an option.
        if after
            .iter()
            .any(|a| cli_surface::command_option(name, before, a).is_some())
        {
            return None;
        }
        // An option still waiting for its value takes `--` as that value in Click.
        if before.last().is_some_and(|last| {
            !last.contains('=')
                && cli_surface::command_option(name, before, last).is_some_and(|p| !p.is_flag)
        }) {
            return None;
        }
        crate::remote::allow_dash_text(after.iter().any(|a| a.starts_with('-')));
        let command = commands::parse(name, &[before, after].concat());
        crate::remote::allow_dash_text(false);
        command
    })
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
        open_log_file(log_path)?;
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

/// Creates the log file up front, so a bad path fails before the command runs.
fn open_log_file(path: &str) -> Result<(), AppError> {
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(_) => Ok(()),
        Err(err) => Err(AppError::config_invalid(
            format!("Could not open log file {path}: {err}"),
            "Pass a writable path to --log-file or fix log_file in the config.",
        )),
    }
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

fn enforce_read_only(runtime: &Runtime, command: &str, args: &Value) -> Result<(), Stop> {
    if !runtime.read_only
        || args.get("dry_run") == Some(&Value::Bool(true))
        || args.get("plan") == Some(&Value::Bool(true))
        // The client checks each batch step, so batches of reads still run.
        || matches!(command, "batch run" | "batch stream")
    {
        return Ok(());
    }
    let spec = command_registry::descriptor_for(command).ok_or(Stop::Fallback)?;
    if spec.side_effect.kind == SideEffectKind::Read {
        return Ok(());
    }
    Err(AppError::read_only_violation(spec.remote_command.unwrap_or(command)).into())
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

    if let Err(stop) = enforce_read_only(runtime, command, &payload_args)
        .and_then(|()| enforce_destructive_confirmation(runtime, command, &payload_args))
    {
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
    fn version_matches_the_remote_script() {
        let contract =
            include_str!("../../../remote_script/AbletonCliRemote/command_backend_contract.py");
        assert!(contract.contains(&format!("\nREMOTE_SCRIPT_VERSION = \"{VERSION}\"\n")));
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
    fn log_file_failures_carry_the_io_error() {
        let dir = std::env::temp_dir().join(format!("ableton-cli-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("cli.log");
        assert!(open_log_file(&log.to_string_lossy()).is_ok());
        assert!(log.exists());
        let error = open_log_file(&dir.join("no/cli.log").to_string_lossy()).unwrap_err();
        assert_eq!(error.code, "CONFIG_INVALID");
        assert!(error.message.contains("No such file"), "{}", error.message);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn parses(line: &str) -> bool {
        let args = words(line);
        parse_command(&args[0], &args[1..]).is_some()
    }

    #[test]
    fn positionals_after_double_dash_may_start_with_a_dash() {
        for line in [
            "tracks list --",
            "scenes name set -- 0 -Intro",
            "scenes name set -- 0 --Chorus",
            "scenes name set -- 0 --help",
            "return-tracks rename -- 0 --Verb",
            "clip name set -- 0 0 --Chorus",
            "transport position set -- -1.5",
            "scenes fire -- -1",
        ] {
            assert!(parses(line), "{line}");
        }
        for line in [
            "scenes name set 0 -Intro",
            "scenes name set 0 --Chorus",
            "scenes fire -1",
            // `--index` would be read as the option once `--` is gone.
            "scenes create -- --index 1",
            // The option takes `--` as its value.
            "scenes create --index -- 1",
            "track volume set --track-index -- 0 0.5",
        ] {
            assert!(!parses(line), "{line}");
        }
    }

    #[test]
    fn every_command_takes_dash_prefixed_positionals_after_double_dash() {
        // These reject a negative send index while parsing, as Python does outside its envelope.
        const REJECTED: [&str; 2] = ["track send get", "track send set"];
        for (path, node) in &cli_surface::surface().commands {
            let positionals: Vec<_> = node
                .params
                .iter()
                .filter(|param| param.kind == "argument")
                .collect();
            if positionals.is_empty() || REJECTED.contains(&path.as_str()) {
                continue;
            }
            let mut line = path.clone();
            for param in node
                .params
                .iter()
                .filter(|p| p.kind == "option" && p.required)
            {
                let number =
                    param.type_class.starts_with("Int") || param.type_class.starts_with("Float");
                let value = if number { "1" } else { "x" };
                line.push_str(&format!(" {} {value}", param.opts[0]));
            }
            line.push_str(" --");
            for param in &positionals {
                line.push_str(match param.type_class.as_str() {
                    "BoolParamType" => " true",
                    class if class.starts_with("Int") => " -1",
                    class if class.starts_with("Float") => " -1.5",
                    _ => " --Chorus",
                });
            }
            assert!(parses(&line), "{line}");
        }
    }

    #[test]
    fn python_number_spellings_parse() {
        for line in [
            "mixer cue-volume set 1e-1",
            "return-track volume set 1 1e0",
            "scenes fire +1",
            "scenes fire 1_0",
            "scenes create --index=+1",
            "tracks create midi --index +1",
            "transport position set 1e3",
            "transport position set 0.00001",
        ] {
            assert!(parses(line), "{line}");
        }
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

    fn runtime(line: &str) -> Runtime {
        let args = words(&format!("--config missing/config.toml --quiet {line} ping"));
        let (root, _) = parse_root(&args).unwrap();
        bootstrap(root).ok().unwrap()
    }

    /// Whether `execute_command` ran the action, and the exit code it returned.
    fn dispatch(runtime: &Runtime, command: &str, args: Value) -> (bool, ExitCode) {
        let mut ran = false;
        let code = execute_command(runtime, command, args, || {
            ran = true;
            Ok(Executed {
                result: Default::default(),
                human: None,
            })
        });
        (ran, code.unwrap())
    }

    #[test]
    fn read_only_blocks_write_commands_before_their_action() {
        let runtime = runtime("--read-only");
        for command in [
            "live-dialog recover",
            "live-set open",
            "screenshot",
            "plugin-window toggle",
            "remix init",
            "audio render",
        ] {
            let Err(Stop::Error(error)) = enforce_read_only(&runtime, command, &json!({})) else {
                panic!("{command} is not blocked");
            };
            assert_eq!(error.code, "READ_ONLY_VIOLATION", "{command}");
            let (ran, code) = dispatch(&runtime, command, json!({ "dry_run": false }));
            assert!(!ran, "{command}");
            assert_eq!(code, ExitCode::from(20), "{command}");
        }
    }

    #[test]
    fn read_only_blocks_completion_install_but_not_show() {
        let error_of =
            |line: &str| read_only_completion_error(&parse_root(&words(line)).unwrap().0);
        let error = error_of("--read-only --install-completion").unwrap();
        assert_eq!(error.code, "READ_ONLY_VIOLATION");
        assert_eq!(error.exit_code as u8, 20);
        assert!(error_of("--install-completion --read-only").is_some());
        assert!(error_of("--install-completion").is_none());
        assert!(error_of("--read-only --show-completion").is_none());
    }

    #[test]
    fn read_only_allows_reads_previews_and_batches() {
        let read_only = runtime("--read-only");
        for (command, args) in [
            ("remix qa", json!({})),
            ("remix inspect", json!({})),
            ("live-dialog status", json!({})),
            ("tracks list", json!({})),
            ("remix apply", json!({ "dry_run": true })),
            ("song build", json!({ "plan": true })),
            ("batch run", json!({})),
        ] {
            let (ran, code) = dispatch(&read_only, command, args);
            assert!(ran, "{command}");
            assert_eq!(code, ExitCode::SUCCESS, "{command}");
        }
        for flag in ["--dry-run", "--plan"] {
            let preview = runtime(&format!("--read-only {flag}"));
            let (ran, code) = dispatch(&preview, "live-dialog recover", json!({}));
            assert!(!ran, "{flag}");
            assert_eq!(code, ExitCode::SUCCESS, "{flag}");
        }
    }
}
