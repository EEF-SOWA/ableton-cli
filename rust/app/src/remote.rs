//! Shared pieces of the remote command groups (Wave 5): argument parsing that mirrors typer, and
//! Python-style values read from remote results.

use serde_json::{Map, Value};

use crate::client::AbletonClient;
use crate::errors::{AppError, ExitCode, Stop};

/// A float argument as typer's `float` accepts it, limited to plain decimals whose Python `repr`
/// equals Rust's. Signs, exponents, underscores, `nan`/`inf` and extreme magnitudes return `None`
/// so the original handles them.
pub fn parse_float_arg(text: &str) -> Option<f64> {
    let plain = !text.is_empty()
        && text.len() <= 15
        && text.chars().all(|c| c.is_ascii_digit() || c == '.')
        && text.matches('.').count() <= 1
        && text.chars().any(|c| c.is_ascii_digit());
    if !plain {
        return None;
    }
    let value: f64 = text.parse().ok()?;
    (value == 0.0 || (1e-4..1e15).contains(&value)).then_some(value)
}

/// A bool argument as click's `BOOL` type accepts it (lowercase spellings only).
pub fn parse_bool_arg(text: &str) -> Option<bool> {
    match text {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Python truthiness of a JSON value (`bool(value)`).
pub fn py_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// What the original reports for an unhandled exception inside a command.
// shortcut: the original also prints a traceback on stderr, which is not reproduced; port it with the logging setup in Wave 8.
pub fn internal_error() -> Stop {
    AppError::with_code(
        "INTERNAL_ERROR",
        "Unexpected internal error",
        Some("Run with --verbose and check stderr/log-file for details.".to_string()),
        ExitCode::InternalError,
        None,
    )
    .into()
}

/// One remote command with its keyword arguments.
pub fn call(
    client: &mut AbletonClient,
    name: &str,
    args: Value,
) -> Result<Map<String, Value>, Stop> {
    let Value::Object(map) = args else {
        unreachable!("remote arguments are always a JSON object");
    };
    Ok(client.execute_remote_command(name, map, None)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn float_args_accept_only_plain_decimals() {
        assert_eq!(parse_float_arg("128"), Some(128.0));
        assert_eq!(parse_float_arg("0.5"), Some(0.5));
        assert_eq!(parse_float_arg("32."), Some(32.0));
        assert_eq!(parse_float_arg("0"), Some(0.0));
        for text in [
            "",
            "-1",
            "+1",
            "1e3",
            "1_0",
            "nan",
            "inf",
            "1.2.3",
            ".",
            "0.00001",
            "1234567890123456",
        ] {
            assert_eq!(parse_float_arg(text), None, "{text:?}");
        }
    }

    #[test]
    fn bool_args_and_truthiness_follow_python() {
        assert_eq!(parse_bool_arg("true"), Some(true));
        assert_eq!(parse_bool_arg("0"), Some(false));
        assert_eq!(parse_bool_arg("TRUE"), None);
        assert!(!py_truthy(&json!(0)) && !py_truthy(&json!(null)) && !py_truthy(&json!([])));
        assert!(py_truthy(&json!(1)) && py_truthy(&json!("x")) && py_truthy(&json!({"a": 1})));
    }
}
