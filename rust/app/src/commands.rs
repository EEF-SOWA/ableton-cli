//! The ported commands, as in `commands/setup.py` (`config`) and `commands/shortcuts.py`.

use std::process::ExitCode;

use serde_json::json;

use crate::config::{self, Scalar};
use crate::errors::{AppError, Stop};
use crate::output::OutputMode;
use crate::pystr::{self, IntParse};
use crate::runtime::{Runtime, execute_command};
use crate::shortcuts;

/// The `--compact` summaries start above this many items in a list.
const COMPACT_THRESHOLD: usize = 20;

pub struct Executed {
    pub result: serde_json::Map<String, serde_json::Value>,
    /// What the human output prints instead of the generic `OK:` block.
    pub human: Option<String>,
}

pub enum Command {
    ConfigInit {
        dry_run: bool,
    },
    ConfigShow,
    ConfigSet {
        key: String,
        value: String,
    },
    Shortcuts {
        query: Option<String>,
        section: Option<String>,
        limit: Option<usize>,
    },
}

impl Command {
    /// The commands the original marks as destructive.
    pub fn writes(&self) -> bool {
        matches!(self, Self::ConfigInit { .. } | Self::ConfigSet { .. })
    }
}

/// Parses the command's own arguments. Anything the original's parser would treat as a usage
/// error or help request returns `None`, so the original reports it.
pub fn parse(name: &str, args: &[String]) -> Option<Command> {
    match (name, args) {
        ("config", [sub, rest @ ..]) => match (sub.as_str(), rest) {
            ("init", []) => Some(Command::ConfigInit { dry_run: false }),
            ("init", [flag]) if flag == "--dry-run" => Some(Command::ConfigInit { dry_run: true }),
            ("show", []) => Some(Command::ConfigShow),
            ("set", [key, value]) if !key.starts_with('-') && !value.starts_with('-') => {
                Some(Command::ConfigSet {
                    key: key.clone(),
                    value: value.clone(),
                })
            }
            _ => None,
        },
        ("shortcuts", options) => parse_shortcuts(options),
        _ => None,
    }
}

fn parse_shortcuts(args: &[String]) -> Option<Command> {
    let (mut query, mut section, mut limit) = (None, None, None);
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline_value) = match token.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (token.as_str(), None),
        };
        if !matches!(name, "--query" | "-q" | "--section" | "--limit") {
            return None;
        }
        let value = match inline_value {
            Some(value) => value,
            None => tokens.next()?.clone(),
        };
        match name {
            "--query" | "-q" => query = Some(value),
            "--section" => section = Some(value),
            _ => match pystr::parse_int(&value) {
                IntParse::Value(count) if count >= 1 => limit = usize::try_from(count).ok(),
                _ => return None,
            },
        }
    }
    Some(Command::Shortcuts {
        query,
        section,
        limit,
    })
}

pub fn execute(command: &Command, runtime: &Runtime) -> Option<ExitCode> {
    let config_path = &runtime.settings.config_path;
    match command {
        Command::ConfigInit { dry_run } => {
            let args = json!({ "path": config_path, "dry_run": dry_run });
            execute_command(runtime, "config init", args, || {
                if !dry_run {
                    require_writable(runtime, "config init")?;
                }
                let result = config::init_config_file(config_path, *dry_run)?;
                Ok(Executed {
                    result,
                    human: None,
                })
            })
        }
        Command::ConfigShow => execute_command(runtime, "config show", json!({}), || {
            Ok(Executed {
                result: runtime.settings.to_public_dict(),
                human: None,
            })
        }),
        Command::ConfigSet { key, value } => {
            let args = json!({ "key": key, "value": value });
            execute_command(runtime, "config set", args, || {
                require_writable(runtime, "config set")?;
                let (config_key, scalar) = parse_set_value(key, value)?;
                let result = config::update_config_value(config_path, &config_key, scalar)?;
                Ok(Executed {
                    result,
                    human: None,
                })
            })
        }
        Command::Shortcuts {
            query,
            section,
            limit,
        } => {
            let args = json!({ "query": query, "section": section, "limit": limit });
            execute_command(runtime, "shortcuts", args, || {
                let found =
                    shortcuts::search_shortcuts(query.as_deref(), section.as_deref(), *limit);
                // shortcut: --compact summaries are left to the original, port compact_payload when a ported result needs them.
                if runtime.compact
                    && runtime.output == OutputMode::Json
                    && found.returned() > COMPACT_THRESHOLD
                {
                    return Err(Stop::Fallback);
                }
                Ok(Executed {
                    result: found.to_object(),
                    human: Some(found.format_human()),
                })
            })
        }
    }
}

/// Blocks a command that writes outside the Ableton client.
fn require_writable(runtime: &Runtime, command: &str) -> Result<(), Stop> {
    if runtime.read_only {
        return Err(AppError::read_only_violation(command).into());
    }
    Ok(())
}

fn parse_set_value(raw_key: &str, raw_value: &str) -> Result<(String, Scalar), Stop> {
    let value = pystr::strip(raw_value);
    if value.is_empty() {
        return Err(AppError::invalid_argument(
            "value must not be empty".to_string(),
            "Pass a non-empty value.",
        )
        .into());
    }
    // shortcut: non-ASCII keys fall back, they need Python's full lowercase rules.
    if !raw_key.is_ascii() {
        return Err(Stop::Fallback);
    }
    let key = pystr::strip(raw_key).to_ascii_lowercase().replace('-', "_");
    match key.as_str() {
        "host" | "auth_token" => Ok((key, Scalar::Str(value.to_string()))),
        "port" | "timeout_ms" | "protocol_version" => match pystr::parse_int(value) {
            IntParse::Value(number) => Ok((key, Scalar::Int(number))),
            IntParse::Invalid => {
                let shown = pystr::repr_ascii(raw_value).ok_or(Stop::Fallback)?;
                Err(AppError::invalid_argument(
                    format!("value for {key} must be an integer, got {shown}"),
                    &format!("Pass an integer value for '{key}'."),
                )
                .into())
            }
            IntParse::Unsupported => Err(Stop::Fallback),
        },
        _ => Err(AppError::invalid_argument(
            format!("unsupported config key: {raw_key}"),
            "Use one of: host, port, timeout_ms, protocol_version, auth_token.",
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_accepts_the_documented_forms() {
        assert!(matches!(
            parse("config", &words("init --dry-run")),
            Some(Command::ConfigInit { dry_run: true })
        ));
        assert!(matches!(
            parse("shortcuts", &words("-q play --section=Transport --limit 3")),
            Some(Command::Shortcuts {
                query: Some(_),
                section: Some(_),
                limit: Some(3)
            })
        ));
    }

    #[test]
    fn parse_leaves_usage_errors_and_help_to_the_original() {
        for (name, line) in [
            ("config", ""),
            ("config", "show extra"),
            ("config", "set port -5"),
            ("config", "init --help"),
            ("shortcuts", "--limit 0"),
            ("shortcuts", "--limit abc"),
            ("shortcuts", "extra"),
            ("shortcuts", "--query"),
            ("shortcuts", "-qplay"),
            ("doctor", ""),
        ] {
            assert!(parse(name, &words(line)).is_none(), "{name} {line}");
        }
    }

    #[test]
    fn set_value_normalizes_the_key_and_validates_the_value() {
        let (key, value) = parse_set_value(" Timeout-MS ", " 250 ").ok().unwrap();
        assert_eq!(key, "timeout_ms");
        assert!(matches!(value, Scalar::Int(250)));
        for (key, value, message) in [
            ("port", "  ", "value must not be empty"),
            (
                "port",
                "x'y",
                "value for port must be an integer, got \"x'y\"",
            ),
            ("nope", "1", "unsupported config key: nope"),
        ] {
            match parse_set_value(key, value) {
                Err(Stop::Error(error)) => assert_eq!(error.message, message),
                _ => panic!("expected an error for {key} {value}"),
            }
        }
    }
}
