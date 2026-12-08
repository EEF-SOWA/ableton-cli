//! Structured errors, as in `src/ableton_cli/errors.py`.

use serde_json::{Map, Value};

/// The process exit codes of `ExitCode` that the ported routes use.
#[derive(Clone, Copy)]
pub enum ExitCode {
    InvalidArgument = 2,
    ConfigInvalid = 3,
    ExecutionFailed = 20,
}

pub struct AppError {
    pub code: &'static str,
    pub message: String,
    pub hint: Option<String>,
    pub exit_code: ExitCode,
    pub details: Option<Map<String, Value>>,
}

impl AppError {
    pub fn invalid_argument(message: String, hint: &str) -> Self {
        Self::new("INVALID_ARGUMENT", message, hint, ExitCode::InvalidArgument)
    }

    pub fn config_invalid(message: String, hint: &str) -> Self {
        Self::new("CONFIG_INVALID", message, hint, ExitCode::ConfigInvalid)
    }

    pub fn read_only_violation(command: &str) -> Self {
        let mut error = Self::new(
            "READ_ONLY_VIOLATION",
            format!("Command '{command}' is blocked in read-only mode"),
            "Run without --read-only to execute write commands.",
            ExitCode::ExecutionFailed,
        );
        let mut details = Map::new();
        details.insert("command".to_string(), Value::String(command.to_string()));
        error.details = Some(details);
        error
    }

    fn new(code: &'static str, message: String, hint: &str, exit_code: ExitCode) -> Self {
        Self {
            code,
            message,
            hint: Some(hint.to_string()),
            exit_code,
            details: None,
        }
    }
}

/// Why a ported route stopped.
pub enum Stop {
    /// The error the original would report.
    Error(Box<AppError>),
    /// Input this port does not model; the original runs the whole command instead.
    Fallback,
}

impl From<AppError> for Stop {
    fn from(error: AppError) -> Self {
        Self::Error(Box::new(error))
    }
}
