//! Structured errors, as in `src/ableton_cli/errors.py`.

use serde_json::{Map, Value, json};

use crate::output;

/// The process exit codes of `ExitCode` (`src/ableton_cli/errors.py`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ExitCode {
    Success = 0,
    InvalidArgument = 2,
    ConfigInvalid = 3,
    AbletonNotConnected = 10,
    RemoteScriptNotDetected = 11,
    Timeout = 12,
    ProtocolMismatch = 13,
    ExecutionFailed = 20,
    InternalError = 99,
}

impl ExitCode {
    pub fn from_i64(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::Success),
            2 => Some(Self::InvalidArgument),
            3 => Some(Self::ConfigInvalid),
            10 => Some(Self::AbletonNotConnected),
            11 => Some(Self::RemoteScriptNotDetected),
            12 => Some(Self::Timeout),
            13 => Some(Self::ProtocolMismatch),
            20 => Some(Self::ExecutionFailed),
            99 => Some(Self::InternalError),
            _ => None,
        }
    }
}

pub fn exit_code_from_error_code(error_code: &str) -> ExitCode {
    match error_code {
        "INVALID_ARGUMENT" | "SET_FILE_INVALID" | "SET_SCHEMA_UNSUPPORTED" => {
            ExitCode::InvalidArgument
        }
        "CONFIG_INVALID" => ExitCode::ConfigInvalid,
        "ABLETON_NOT_REACHABLE" => ExitCode::AbletonNotConnected,
        "REMOTE_SCRIPT_NOT_INSTALLED" => ExitCode::RemoteScriptNotDetected,
        "REMOTE_SCRIPT_INCOMPATIBLE"
        | "PROTOCOL_VERSION_MISMATCH"
        | "PROTOCOL_INVALID_RESPONSE"
        | "PROTOCOL_MALFORMED_JSON"
        | "PROTOCOL_CONNECTION_CLOSED"
        | "PROTOCOL_REQUEST_ID_MISMATCH" => ExitCode::ProtocolMismatch,
        "TIMEOUT" => ExitCode::Timeout,
        "INTERNAL_ERROR" => ExitCode::InternalError,
        _ => ExitCode::ExecutionFailed,
    }
}

#[derive(Clone, Debug)]
pub struct AppError {
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    pub exit_code: ExitCode,
    pub details: Option<Box<Map<String, Value>>>,
}

impl AppError {
    pub fn with_code(
        code: impl Into<String>,
        message: impl Into<String>,
        hint: Option<String>,
        exit_code: ExitCode,
        details: Option<Map<String, Value>>,
    ) -> Self {
        let details = details.filter(|map| !map.is_empty()).map(Box::new);
        Self {
            code: code.into(),
            message: message.into(),
            hint,
            exit_code,
            details,
        }
    }

    pub fn to_payload(&self) -> Value {
        json!({
            "code": self.code,
            "message": self.message,
            "hint": self.hint,
            "details": self.details,
        })
    }

    pub fn invalid_argument(message: impl Into<String>, hint: &str) -> Self {
        Self::new("INVALID_ARGUMENT", message, hint, ExitCode::InvalidArgument)
    }

    pub fn config_invalid(message: impl Into<String>, hint: &str) -> Self {
        Self::new("CONFIG_INVALID", message, hint, ExitCode::ConfigInvalid)
    }

    pub fn protocol_error(code: &'static str, message: impl Into<String>, hint: &str) -> Self {
        Self::new(code, message, hint, ExitCode::ProtocolMismatch)
    }

    pub fn ableton_not_reachable(message: impl Into<String>, hint: &str) -> Self {
        Self::new(
            "ABLETON_NOT_REACHABLE",
            message,
            hint,
            ExitCode::AbletonNotConnected,
        )
    }

    pub fn timeout(message: impl Into<String>, hint: &str) -> Self {
        Self::new("TIMEOUT", message, hint, ExitCode::Timeout)
    }

    pub fn remote_script_incompatible(message: impl Into<String>, hint: &str) -> Self {
        Self::new(
            "REMOTE_SCRIPT_INCOMPATIBLE",
            message,
            hint,
            ExitCode::ProtocolMismatch,
        )
    }

    pub fn remote_script_not_installed(
        message: impl Into<String>,
        hint: &str,
        details: Option<Map<String, Value>>,
    ) -> Self {
        Self::with_code(
            "REMOTE_SCRIPT_NOT_INSTALLED",
            message,
            Some(hint.to_string()),
            ExitCode::RemoteScriptNotDetected,
            details,
        )
    }

    pub fn read_only_violation(command: &str) -> Self {
        let mut details = Map::new();
        details.insert("command".to_string(), Value::String(command.to_string()));
        Self::with_code(
            "READ_ONLY_VIOLATION",
            format!("Command '{command}' is blocked in read-only mode"),
            Some("Run without --read-only to execute write commands.".to_string()),
            ExitCode::ExecutionFailed,
            Some(details),
        )
    }

    pub fn confirmation_required(
        command: &str,
        remote_command: Option<&str>,
        side_effect: Value,
    ) -> Self {
        let details = output::object(json!({
            "command": command,
            "remote_command": remote_command,
            "side_effect": side_effect,
        }));
        Self::with_code(
            "CONFIRMATION_REQUIRED",
            format!("Command '{command}' requires confirmation"),
            Some(
                "Pass --yes together with --require-confirmation to execute this command."
                    .to_string(),
            ),
            ExitCode::ExecutionFailed,
            Some(details),
        )
    }

    pub fn remote_error(error: &Map<String, Value>) -> Self {
        let code = error
            .get("code")
            .map(py_str_value)
            .unwrap_or_else(|| "INTERNAL_ERROR".to_string());
        let message = error
            .get("message")
            .map(py_str_value)
            .unwrap_or_else(|| "Remote command failed".to_string());
        let hint = error.get("hint").and_then(|v| {
            if v.is_null() {
                None
            } else {
                Some(py_str_value(v))
            }
        });
        let mut merged = Map::new();
        merged.insert("remote".to_string(), Value::Object(error.clone()));
        if let Some(Value::Object(extra)) = error.get("details") {
            for (k, v) in extra {
                merged.insert(k.clone(), v.clone());
            }
        }
        let exit_code = exit_code_from_error_code(&code);
        Self::with_code(code, message, hint, exit_code, Some(merged))
    }

    fn new(
        code: &'static str,
        message: impl Into<String>,
        hint: &str,
        exit_code: ExitCode,
    ) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            hint: Some(hint.to_string()),
            exit_code,
            details: None,
        }
    }
}

fn py_str_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Null => "None".to_string(),
        other => other.to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_map_to_expected_exit_codes() {
        assert_eq!(
            exit_code_from_error_code("ABLETON_NOT_REACHABLE"),
            ExitCode::AbletonNotConnected
        );
        assert_eq!(
            exit_code_from_error_code("PROTOCOL_MALFORMED_JSON"),
            ExitCode::ProtocolMismatch
        );
        assert_eq!(exit_code_from_error_code("TIMEOUT"), ExitCode::Timeout);
        assert_eq!(
            exit_code_from_error_code("REMOTE_SCRIPT_NOT_INSTALLED"),
            ExitCode::RemoteScriptNotDetected
        );
        assert_eq!(
            exit_code_from_error_code("UNKNOWN_CUSTOM_ERROR"),
            ExitCode::ExecutionFailed
        );
    }

    #[test]
    fn remote_error_merges_remote_and_details() {
        let raw = output::object(json!({
            "code": "INVALID_ARGUMENT",
            "message": "bad param",
            "hint": "fix it",
            "details": {"field": "tempo"}
        }));
        let err = AppError::remote_error(&raw);
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert_eq!(err.exit_code, ExitCode::InvalidArgument);
        let details = err.details.as_ref().unwrap();
        assert_eq!(details["field"], json!("tempo"));
        assert!(details.contains_key("remote"));
    }
}
