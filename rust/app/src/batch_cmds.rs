//! The `batch` command group (`run` and `stream`), as in `commands/batch.py`.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufRead, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::capabilities::parse_supported_commands;
use crate::client::AbletonClient;
use crate::command_registry;
use crate::commands::Executed;
use crate::errors::{AppError, ExitCode as AppExitCode, Stop};
use crate::output;
use crate::pystr::{self, IntParse};
use crate::remote::{internal_error, require_non_empty_string};
use crate::runtime::{Runtime, execute_command};

const ASSERT_OPERATORS: [&str; 6] = ["eq", "gt", "gte", "lt", "lte", "ne"];
const DEFAULT_RETRY_CODES: [&str; 1] = ["REMOTE_BUSY"];

pub enum Batch {
    Run {
        steps_file: Option<String>,
        steps_json: Option<String>,
        steps_stdin: bool,
        continue_on_error: bool,
    },
    Stream {
        continue_on_error: bool,
    },
}

#[derive(Clone, Debug)]
struct RetrySpec {
    max_attempts: i64,
    backoff_ms: i64,
    on: BTreeSet<String>,
}

#[derive(Clone, Debug)]
struct AssertCondition {
    source: String,
    path: String,
    op: String,
    value: Value,
}

impl AssertCondition {
    fn to_value(&self) -> Value {
        json!({
            "source": self.source,
            "path": self.path,
            "op": self.op,
            "value": self.value,
        })
    }
}

#[derive(Clone, Debug)]
struct BatchStep {
    name: String,
    args: Map<String, Value>,
    retry: Option<RetrySpec>,
    asserts: Vec<AssertCondition>,
}

#[derive(Clone, Debug)]
struct PreflightSpec {
    protocol_version: Option<i64>,
    command_set_hash: Option<String>,
    required_commands: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
struct BatchSpec {
    preflight: Option<PreflightSpec>,
    steps: Vec<BatchStep>,
}

fn split_option(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

/// Parses `batch` subcommands (`run`, `stream`). Any unrecognized option, duplicate flag,
/// missing value, positional argument, or `--help` returns `None` so the original reports it.
pub fn parse(args: &[String]) -> Option<Batch> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "run" => parse_run(rest),
        "stream" => parse_stream(rest),
        _ => None,
    }
}

fn parse_run(args: &[String]) -> Option<Batch> {
    let mut steps_file: Option<String> = None;
    let mut steps_json: Option<String> = None;
    let mut steps_stdin = false;
    let mut continue_on_error = false;

    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline) = split_option(token);
        match (name, inline) {
            ("--steps-file", _) => {
                if steps_file.is_some() {
                    return None;
                }
                let value = match inline {
                    Some(v) => v.to_string(),
                    None => tokens.next()?.clone(),
                };
                steps_file = Some(value);
            }
            ("--steps-json", _) => {
                if steps_json.is_some() {
                    return None;
                }
                let value = match inline {
                    Some(v) => v.to_string(),
                    None => tokens.next()?.clone(),
                };
                steps_json = Some(value);
            }
            ("--steps-stdin", None) => {
                if steps_stdin {
                    return None;
                }
                steps_stdin = true;
            }
            ("--continue-on-error", None) => {
                if continue_on_error {
                    return None;
                }
                continue_on_error = true;
            }
            _ => return None,
        }
    }

    Some(Batch::Run {
        steps_file,
        steps_json,
        steps_stdin,
        continue_on_error,
    })
}

fn parse_stream(args: &[String]) -> Option<Batch> {
    let mut continue_on_error = false;
    for token in args {
        if token == "--continue-on-error" {
            if continue_on_error {
                return None;
            }
            continue_on_error = true;
        } else {
            return None;
        }
    }
    Some(Batch::Stream { continue_on_error })
}

fn extract_py_int(value: &Value, allow_bool_fallback: bool) -> Result<Option<i64>, Stop> {
    match value {
        Value::Number(num) => Ok(num.as_i64()),
        Value::Bool(flag) => {
            if allow_bool_fallback {
                Err(Stop::Fallback)
            } else {
                Ok(Some(i64::from(*flag)))
            }
        }
        _ => Ok(None),
    }
}

fn parse_retry_object(
    raw_retry: Option<&Value>,
    step_index: usize,
    allow_fallback: bool,
) -> Result<Option<RetrySpec>, Stop> {
    let Some(raw_retry) = raw_retry else {
        return Ok(None);
    };
    if raw_retry.is_null() {
        return Ok(None);
    }
    let Some(map) = raw_retry.as_object() else {
        return Err(AppError::invalid_argument(
            format!("steps[{step_index}].retry must be an object"),
            "Use retry object: {'max_attempts': 3, 'backoff_ms': 200, 'on': ['TIMEOUT']}.",
        )
        .into());
    };

    let max_attempts = match map.get("max_attempts") {
        None => 1,
        Some(v) => match extract_py_int(v, allow_fallback)? {
            Some(n) if n >= 1 => n,
            _ => {
                return Err(AppError::invalid_argument(
                    format!("steps[{step_index}].retry.max_attempts must be an integer >= 1"),
                    "Set max_attempts to 1 or greater.",
                )
                .into());
            }
        },
    };

    let backoff_ms = match map.get("backoff_ms") {
        None => 0,
        Some(v) => match extract_py_int(v, allow_fallback)? {
            Some(n) if n >= 0 => n,
            _ => {
                return Err(AppError::invalid_argument(
                    format!("steps[{step_index}].retry.backoff_ms must be an integer >= 0"),
                    "Set backoff_ms to 0 or greater.",
                )
                .into());
            }
        },
    };

    let mut retry_on = BTreeSet::new();
    match map.get("on") {
        None => {
            for code in DEFAULT_RETRY_CODES {
                retry_on.insert(code.to_string());
            }
        }
        Some(Value::Array(items)) if !items.is_empty() => {
            for (code_index, raw_code) in items.iter().enumerate() {
                let Some(text) = raw_code.as_str() else {
                    return Err(AppError::invalid_argument(
                        format!("steps[{step_index}].retry.on[{code_index}] must be a string"),
                        "Use uppercase error-code strings.",
                    )
                    .into());
                };
                let normalized = require_non_empty_string(
                    "retry.on",
                    text,
                    &format!("steps[{step_index}].retry.on[{code_index}] must be non-empty."),
                )?;
                retry_on.insert(normalized);
            }
        }
        Some(_) => {
            return Err(AppError::invalid_argument(
                format!("steps[{step_index}].retry.on must be a non-empty array of error codes"),
                "Use retry.on such as ['TIMEOUT', 'REMOTE_BUSY'].",
            )
            .into());
        }
    }

    Ok(Some(RetrySpec {
        max_attempts,
        backoff_ms,
        on: retry_on,
    }))
}

fn parse_assert_object(
    raw_assert: Option<&Value>,
    step_index: usize,
) -> Result<Vec<AssertCondition>, Stop> {
    let Some(raw_assert) = raw_assert else {
        return Ok(Vec::new());
    };
    if raw_assert.is_null() {
        return Ok(Vec::new());
    }

    let raw_conditions: Vec<&Value> = match raw_assert {
        Value::Object(_) => vec![raw_assert],
        Value::Array(items) => {
            if items.is_empty() {
                return Err(AppError::invalid_argument(
                    format!("steps[{step_index}].assert must not be an empty array"),
                    "Provide at least one assert condition object.",
                )
                .into());
            }
            items.iter().collect()
        }
        _ => {
            return Err(AppError::invalid_argument(
                format!("steps[{step_index}].assert must be an object or array"),
                "Use assert object: {'path': 'tempo', 'op': 'gte', 'value': 120.0}.",
            )
            .into());
        }
    };

    let mut parsed = Vec::with_capacity(raw_conditions.len());
    for (cond_idx, raw_cond) in raw_conditions.into_iter().enumerate() {
        let Some(map) = raw_cond.as_object() else {
            return Err(AppError::invalid_argument(
                format!("steps[{step_index}].assert[{cond_idx}] must be an object"),
                "Use assert object fields: path/op/value/source.",
            )
            .into());
        };
        let source = match map.get("source") {
            None => "previous",
            Some(Value::String(s)) if s == "previous" || s == "current" => s.as_str(),
            Some(_) => {
                return Err(AppError::invalid_argument(
                    format!(
                        "steps[{step_index}].assert[{cond_idx}].source must be previous or current"
                    ),
                    "Set assert source to 'previous' or 'current'.",
                )
                .into());
            }
        };
        let Some(raw_path) = map.get("path").and_then(Value::as_str) else {
            return Err(AppError::invalid_argument(
                format!("steps[{step_index}].assert[{cond_idx}].path must be a string"),
                "Use dot notation such as 'tempo' or 'tracks.0.name'.",
            )
            .into());
        };
        let path = require_non_empty_string(
            "assert.path",
            raw_path,
            &format!("steps[{step_index}].assert[{cond_idx}].path must be non-empty."),
        )?;
        let Some(raw_op) = map
            .get("op")
            .and_then(Value::as_str)
            .filter(|op| ASSERT_OPERATORS.contains(op))
        else {
            let allowed = ASSERT_OPERATORS.join(", ");
            return Err(AppError::invalid_argument(
                format!("steps[{step_index}].assert[{cond_idx}].op must be one of: {allowed}"),
                "Set assert op to one of the supported operators.",
            )
            .into());
        };
        let Some(value) = map.get("value") else {
            return Err(AppError::invalid_argument(
                format!("steps[{step_index}].assert[{cond_idx}].value is required"),
                "Set expected value for assertion comparison.",
            )
            .into());
        };

        parsed.push(AssertCondition {
            source: source.to_string(),
            path,
            op: raw_op.to_string(),
            value: value.clone(),
        });
    }

    Ok(parsed)
}

fn parse_preflight_object(
    raw_preflight: Option<&Value>,
    source_name: &str,
    allow_fallback: bool,
) -> Result<Option<PreflightSpec>, Stop> {
    let Some(raw_preflight) = raw_preflight else {
        return Ok(None);
    };
    match raw_preflight {
        Value::Null | Value::Bool(false) => return Ok(None),
        Value::Bool(true) => {
            return Ok(Some(PreflightSpec {
                protocol_version: None,
                command_set_hash: None,
                required_commands: None,
            }));
        }
        Value::Object(_) => {}
        _ => {
            return Err(AppError::invalid_argument(
                format!("{source_name}.preflight must be an object or boolean"),
                "Use preflight object with protocol_version/command_set_hash/required_commands.",
            )
            .into());
        }
    }

    let map = raw_preflight
        .as_object()
        .expect("checked Value::Object above");
    let protocol_version = match map.get("protocol_version") {
        None => None,
        Some(v) => match extract_py_int(v, allow_fallback)? {
            Some(n) => Some(n),
            None => {
                return Err(AppError::invalid_argument(
                    format!("{source_name}.preflight.protocol_version must be an integer"),
                    "Set preflight.protocol_version to a positive integer.",
                )
                .into());
            }
        },
    };

    let command_set_hash = match map.get("command_set_hash") {
        None => None,
        Some(v) => {
            let Some(raw_hash) = v.as_str() else {
                return Err(AppError::invalid_argument(
                    format!("{source_name}.preflight.command_set_hash must be a string"),
                    "Set preflight.command_set_hash to a non-empty hash string.",
                )
                .into());
            };
            Some(require_non_empty_string(
                "command_set_hash",
                raw_hash,
                &format!("{source_name}.preflight.command_set_hash must be non-empty."),
            )?)
        }
    };

    let required_commands = match map.get("required_commands") {
        None => None,
        Some(Value::Array(items)) => {
            let mut cmds = Vec::with_capacity(items.len());
            for (index, raw_name) in items.iter().enumerate() {
                let Some(text) = raw_name.as_str() else {
                    return Err(AppError::invalid_argument(
                        format!(
                            "{source_name}.preflight.required_commands[{index}] must be a string"
                        ),
                        "Use non-empty command-name strings.",
                    )
                    .into());
                };
                cmds.push(require_non_empty_string(
                    "required_commands",
                    text,
                    &format!(
                        "{source_name}.preflight.required_commands[{index}] must be non-empty."
                    ),
                )?);
            }
            Some(cmds)
        }
        Some(_) => {
            return Err(AppError::invalid_argument(
                format!("{source_name}.preflight.required_commands must be an array"),
                "Use required_commands such as ['ping', 'tracks_list'].",
            )
            .into());
        }
    };

    Ok(Some(PreflightSpec {
        protocol_version,
        command_set_hash,
        required_commands,
    }))
}

fn parse_batch_object(
    payload: &Value,
    source_name: &str,
    allow_fallback: bool,
) -> Result<BatchSpec, Stop> {
    let Some(root) = payload.as_object() else {
        return Err(AppError::invalid_argument(
            format!("{source_name} root must be an object"),
            "Use JSON object format: {'steps': [{...}]}",
        )
        .into());
    };

    let Some(raw_steps) = root.get("steps").and_then(Value::as_array) else {
        return Err(AppError::invalid_argument(
            "steps must be an array",
            "Use JSON object format: {'steps': [{...}]}",
        )
        .into());
    };
    if raw_steps.is_empty() {
        return Err(AppError::invalid_argument(
            "steps must not be empty",
            "Add at least one step in steps file.",
        )
        .into());
    }

    let mut steps = Vec::with_capacity(raw_steps.len());
    for (index, raw_step) in raw_steps.iter().enumerate() {
        let Some(step_map) = raw_step.as_object() else {
            return Err(AppError::invalid_argument(
                format!("steps[{index}] must be an object"),
                "Each step must include name and optional args.",
            )
            .into());
        };
        let Some(raw_name) = step_map.get("name").and_then(Value::as_str) else {
            return Err(AppError::invalid_argument(
                format!("steps[{index}].name must be a string"),
                "Use a remote command name string.",
            )
            .into());
        };
        let name = require_non_empty_string(
            "name",
            raw_name,
            &format!("steps[{index}].name must be non-empty."),
        )?;
        let args = match step_map.get("args") {
            None => Map::new(),
            Some(Value::Object(map)) => map.clone(),
            Some(_) => {
                return Err(AppError::invalid_argument(
                    format!("steps[{index}].args must be an object"),
                    "Use a JSON object for step args.",
                )
                .into());
            }
        };

        let retry = parse_retry_object(step_map.get("retry"), index, allow_fallback)?;
        let asserts = parse_assert_object(step_map.get("assert"), index)?;
        steps.push(BatchStep {
            name,
            args,
            retry,
            asserts,
        });
    }

    let preflight = parse_preflight_object(root.get("preflight"), source_name, allow_fallback)?;
    Ok(BatchSpec { preflight, steps })
}

fn parse_batch_payload(raw: &str, source_name: &str) -> Result<BatchSpec, Stop> {
    // Python formats `json.JSONDecodeError.msg` on malformed JSON (and accepts NaN/Infinity);
    // fall back so the exact syntax wording matches.
    let payload: Value = serde_json::from_str(raw).map_err(|_| Stop::Fallback)?;
    parse_batch_object(&payload, source_name, true)
}

fn py_json_decode_msg(err: &serde_json::Error) -> String {
    let text = err.to_string();
    if text.starts_with("EOF while parsing an object") || text.starts_with("key must be a string") {
        "Expecting property name enclosed in double quotes".to_string()
    } else if text.starts_with("expected value")
        || text.starts_with("expected ident")
        || text.starts_with("EOF while parsing a list")
        || text.starts_with("EOF while parsing a value")
    {
        "Expecting value".to_string()
    } else if text.starts_with("EOF while parsing a string") {
        "Unterminated string starting at".to_string()
    } else if text.starts_with("trailing characters") {
        "Extra data".to_string()
    } else if text.starts_with("trailing comma") {
        "Illegal trailing comma before end of object".to_string()
    } else {
        text
    }
}

fn extract_path_value<'a>(payload: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = payload;
    for token in path.split('.') {
        match current {
            Value::Object(map) => {
                current = map.get(token)?;
            }
            Value::Array(items) => {
                let IntParse::Value(idx) = pystr::parse_int(token) else {
                    return None;
                };
                let idx = usize::try_from(idx).ok()?;
                current = items.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

fn py_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "int"
            } else {
                "float"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn py_cmp_int_float(i: i128, f: f64) -> std::cmp::Ordering {
    if f < -1e18 {
        std::cmp::Ordering::Greater
    } else if f > 1e18 {
        std::cmp::Ordering::Less
    } else {
        let trunc = f.trunc() as i128;
        match i.cmp(&trunc) {
            std::cmp::Ordering::Equal => 0.0_f64.partial_cmp(&f.fract()).unwrap(),
            ord => ord,
        }
    }
}

fn py_cmp_numbers(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    enum Num {
        Int(i128),
        Float(f64),
    }
    let to_num = |v: &Value| -> Option<Num> {
        match v {
            Value::Bool(flag) => Some(Num::Int(i128::from(*flag))),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Some(Num::Int(i128::from(i)))
                } else if let Some(u) = n.as_u64() {
                    Some(Num::Int(i128::from(u)))
                } else {
                    n.as_f64().map(Num::Float)
                }
            }
            _ => None,
        }
    };
    match (to_num(a)?, to_num(b)?) {
        (Num::Int(x), Num::Int(y)) => Some(x.cmp(&y)),
        (Num::Int(x), Num::Float(y)) => Some(py_cmp_int_float(x, y)),
        (Num::Float(x), Num::Int(y)) => Some(py_cmp_int_float(y, x).reverse()),
        (Num::Float(x), Num::Float(y)) => x.partial_cmp(&y),
    }
}

fn py_eq(a: &Value, b: &Value) -> bool {
    if let Some(ord) = py_cmp_numbers(a, b) {
        return ord == std::cmp::Ordering::Equal;
    }
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(xi, yi)| py_eq(xi, yi))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => false,
    }
}

fn py_cmp(a: &Value, b: &Value, op_sym: &str) -> Result<std::cmp::Ordering, String> {
    if let Some(ord) = py_cmp_numbers(a, b) {
        return Ok(ord);
    }
    match (a, b) {
        (Value::String(x), Value::String(y)) => Ok(x.cmp(y)),
        (Value::Array(x), Value::Array(y)) => {
            for (xi, yi) in x.iter().zip(y.iter()) {
                let ord = py_cmp(xi, yi, op_sym)?;
                if ord != std::cmp::Ordering::Equal {
                    return Ok(ord);
                }
            }
            Ok(x.len().cmp(&y.len()))
        }
        _ => Err(format!(
            "'{op_sym}' not supported between instances of '{}' and '{}'",
            py_type_name(a),
            py_type_name(b)
        )),
    }
}

fn assert_match(op: &str, actual: &Value, expected: &Value) -> Result<bool, String> {
    match op {
        "eq" => Ok(py_eq(actual, expected)),
        "ne" => Ok(!py_eq(actual, expected)),
        "gt" => py_cmp(actual, expected, ">").map(|o| o == std::cmp::Ordering::Greater),
        "gte" => py_cmp(actual, expected, ">=").map(|o| o != std::cmp::Ordering::Less),
        "lt" => py_cmp(actual, expected, "<").map(|o| o == std::cmp::Ordering::Less),
        "lte" => py_cmp(actual, expected, "<=").map(|o| o != std::cmp::Ordering::Greater),
        _ => unreachable!("assert op validated during parsing"),
    }
}

fn assert_failure_error(
    step_index: usize,
    condition: &AssertCondition,
    reason: String,
    actual: Value,
) -> AppError {
    let details = output::object(json!({
        "step_index": step_index,
        "condition": condition.to_value(),
        "reason": reason,
        "actual": actual,
    }));
    AppError::with_code(
        "BATCH_ASSERT_FAILED",
        format!("Batch assert failed at step {step_index}"),
        Some("Fix batch assert conditions or preceding step behavior.".to_string()),
        AppExitCode::ExecutionFailed,
        Some(details),
    )
}

fn evaluate_assertions(
    step_index: usize,
    source: &str,
    conditions: &[AssertCondition],
    payload: Option<&Value>,
) -> Result<(), AppError> {
    let mut scoped = conditions.iter().filter(|c| c.source == source).peekable();
    let Some(&first) = scoped.peek() else {
        return Ok(());
    };
    let Some(payload) = payload else {
        return Err(assert_failure_error(
            step_index,
            first,
            format!("{source} payload is missing"),
            Value::Null,
        ));
    };

    for condition in scoped {
        let Some(actual) = extract_path_value(payload, &condition.path) else {
            return Err(assert_failure_error(
                step_index,
                condition,
                format!("path not found: {}", condition.path),
                Value::Null,
            ));
        };
        match assert_match(&condition.op, actual, &condition.value) {
            Ok(true) => {}
            Ok(false) => {
                return Err(assert_failure_error(
                    step_index,
                    condition,
                    "comparison failed".to_string(),
                    actual.clone(),
                ));
            }
            Err(exc) => {
                return Err(assert_failure_error(
                    step_index,
                    condition,
                    format!("type mismatch: {exc}"),
                    actual.clone(),
                ));
            }
        }
    }
    Ok(())
}

fn run_preflight(
    client: &mut AbletonClient,
    preflight: &PreflightSpec,
    default_protocol_version: i64,
) -> Result<Value, AppError> {
    let ping_result = client.ping().map_err(|exc| {
        let hint = exc.hint.filter(|h| !h.is_empty()).unwrap_or_else(|| {
            "Fix protocol/capability mismatch before retrying batch.".to_string()
        });
        AppError::with_code(
            "BATCH_PREFLIGHT_FAILED",
            "Batch preflight failed while validating ping/capabilities",
            Some(hint),
            AppExitCode::ExecutionFailed,
            Some(output::object(json!({
                "error_code": exc.code,
                "message": exc.message,
            }))),
        )
    })?;
    let supported_commands = parse_supported_commands(&ping_result).map_err(|exc| {
        let hint = exc.hint.filter(|h| !h.is_empty()).unwrap_or_else(|| {
            "Fix protocol/capability mismatch before retrying batch.".to_string()
        });
        AppError::with_code(
            "BATCH_PREFLIGHT_FAILED",
            "Batch preflight failed while validating ping/capabilities",
            Some(hint),
            AppExitCode::ExecutionFailed,
            Some(output::object(json!({
                "error_code": exc.code,
                "message": exc.message,
            }))),
        )
    })?;

    let expected_protocol = preflight
        .protocol_version
        .unwrap_or(default_protocol_version);
    let remote_protocol = ping_result
        .get("protocol_version")
        .cloned()
        .unwrap_or(Value::Null);
    if !py_eq(&remote_protocol, &json!(expected_protocol)) {
        return Err(AppError::with_code(
            "BATCH_PREFLIGHT_FAILED",
            "Batch preflight protocol_version mismatch",
            Some("Align CLI protocol version and Remote Script protocol version.".to_string()),
            AppExitCode::ExecutionFailed,
            Some(output::object(json!({
                "expected_protocol_version": expected_protocol,
                "remote_protocol_version": remote_protocol,
            }))),
        ));
    }

    let remote_hash = ping_result
        .get("command_set_hash")
        .cloned()
        .unwrap_or(Value::Null);
    if let Some(expected_hash) = preflight.command_set_hash.as_deref()
        && remote_hash.as_str() != Some(expected_hash)
    {
        return Err(AppError::with_code(
            "BATCH_PREFLIGHT_FAILED",
            "Batch preflight command_set_hash mismatch",
            Some("Update Remote Script or batch preflight command_set_hash.".to_string()),
            AppExitCode::ExecutionFailed,
            Some(output::object(json!({
                "expected_command_set_hash": expected_hash,
                "remote_command_set_hash": remote_hash,
            }))),
        ));
    }

    let required: BTreeSet<String> = match &preflight.required_commands {
        Some(cmds) => cmds.iter().cloned().collect(),
        None => command_registry::required_remote_commands()
            .into_iter()
            .map(str::to_string)
            .collect(),
    };
    let missing: Vec<String> = required.difference(&supported_commands).cloned().collect();
    if !missing.is_empty() {
        return Err(AppError::with_code(
            "BATCH_PREFLIGHT_FAILED",
            "Batch preflight detected missing required commands",
            Some("Reinstall Remote Script and restart Ableton Live.".to_string()),
            AppExitCode::ExecutionFailed,
            Some(output::object(json!({
                "missing_required_commands": missing,
                "required_command_count": required.len(),
                "supported_command_count": supported_commands.len(),
            }))),
        ));
    }

    Ok(json!({
        "checked": true,
        "protocol_version": remote_protocol,
        "command_set_hash": remote_hash,
        "required_command_count": required.len(),
        "supported_command_count": supported_commands.len(),
    }))
}

fn new_idempotency_key() -> String {
    let mut bytes = [0u8; 16];
    let filled = File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok();
    if !filled {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = u64::from(std::process::id());
        let hi = (nanos as u64) ^ (pid.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let lo = ((nanos >> 64) as u64) ^ seq.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bytes[..8].copy_from_slice(&hi.to_be_bytes());
        bytes[8..].copy_from_slice(&lo.to_be_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut hex = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn annotate_step_timeout(exc: &mut AppError, step_index: usize, name: &str) {
    if exc.code != "TIMEOUT" {
        return;
    }
    let mut details = exc.details.take().map(|b| *b).unwrap_or_default();
    let may_have_executed = details
        .get("may_have_executed")
        .cloned()
        .unwrap_or(Value::Null);
    details.insert("step_index".to_string(), json!(step_index));
    details.insert("name".to_string(), json!(name));
    details.insert("may_have_executed".to_string(), may_have_executed);
    exc.details = Some(Box::new(details));
}

fn annotate_step_failure(exc: &mut AppError, step_index: usize, name: &str, results: &[Value]) {
    let mut details = exc.details.take().map(|b| *b).unwrap_or_default();
    details.insert("step_index".to_string(), json!(step_index));
    details.insert("step_name".to_string(), json!(name));
    details.insert("completed_steps".to_string(), json!(results.len()));
    details.insert("results".to_string(), Value::Array(results.to_vec()));
    exc.details = Some(Box::new(details));
}

fn execute_step(
    client: &mut AbletonClient,
    step: &BatchStep,
    step_index: usize,
) -> Result<(Map<String, Value>, i64), AppError> {
    let Some(retry) = &step.retry else {
        return match client.execute_remote_command(&step.name, step.args.clone(), None) {
            Ok(result) => Ok((result, 1)),
            Err(mut exc) => {
                annotate_step_timeout(&mut exc, step_index, &step.name);
                Err(exc)
            }
        };
    };

    // Reused across every attempt so the Remote Script can replay its stored response.
    let idempotency_key = new_idempotency_key();
    let mut attempt: i64 = 0;
    loop {
        attempt += 1;
        match client.execute_remote_command(&step.name, step.args.clone(), Some(&idempotency_key)) {
            Ok(result) => return Ok((result, attempt)),
            Err(mut exc) => {
                annotate_step_timeout(&mut exc, step_index, &step.name);
                if !retry.on.contains(&exc.code) {
                    return Err(exc);
                }
                if attempt >= retry.max_attempts {
                    let retry_on_sorted: Vec<String> = retry.on.iter().cloned().collect();
                    let details = output::object(json!({
                        "step_index": step_index,
                        "name": step.name,
                        "attempts": attempt,
                        "retry_on": retry_on_sorted,
                        "last_error": exc.to_payload(),
                    }));
                    return Err(AppError::with_code(
                        "BATCH_RETRY_EXHAUSTED",
                        format!("Retry exhausted for step {step_index}"),
                        Some(
                            "Increase retry.max_attempts or fix underlying command errors."
                                .to_string(),
                        ),
                        AppExitCode::ExecutionFailed,
                        Some(details),
                    ));
                }
                let shift = u32::try_from((attempt - 1).min(63)).unwrap_or(63);
                let factor = 1u64.checked_shl(shift).unwrap_or(u64::MAX);
                let sleep_ms = u64::try_from(retry.backoff_ms)
                    .unwrap_or(0)
                    .saturating_mul(factor);
                if sleep_ms > 0 {
                    thread::sleep(Duration::from_millis(sleep_ms));
                }
            }
        }
    }
}

fn run_step_with_assertions(
    client: &mut AbletonClient,
    step: &BatchStep,
    step_index: usize,
    previous_result: Option<&Value>,
) -> Result<(Value, i64), AppError> {
    evaluate_assertions(step_index, "previous", &step.asserts, previous_result)?;
    let (step_result_map, attempts) = execute_step(client, step, step_index)?;
    let step_result = Value::Object(step_result_map);
    evaluate_assertions(step_index, "current", &step.asserts, Some(&step_result))?;
    Ok((step_result, attempts))
}

fn execute_batch_spec(
    runtime: &Runtime,
    client: &mut AbletonClient,
    spec: &BatchSpec,
    continue_on_error: bool,
) -> Result<Map<String, Value>, AppError> {
    let preflight_result = match &spec.preflight {
        Some(preflight) => run_preflight(client, preflight, runtime.settings.protocol_version)?,
        None => Value::Null,
    };

    let mut results: Vec<Value> = Vec::with_capacity(spec.steps.len());
    let mut failed_step_indices: Vec<usize> = Vec::new();
    let mut previous_result: Option<Value> = None;

    for (step_index, step) in spec.steps.iter().enumerate() {
        match run_step_with_assertions(client, step, step_index, previous_result.as_ref()) {
            Ok((step_result, attempts)) => {
                results.push(json!({
                    "index": step_index,
                    "name": step.name,
                    "ok": true,
                    "attempts": attempts,
                    "result": step_result,
                }));
                previous_result = Some(step_result);
            }
            Err(mut exc) => {
                if !continue_on_error {
                    annotate_step_failure(&mut exc, step_index, &step.name, &results);
                    return Err(exc);
                }
                failed_step_indices.push(step_index);
                results.push(json!({
                    "index": step_index,
                    "name": step.name,
                    "ok": false,
                    "result": null,
                    "error": exc.to_payload(),
                }));
                // A failed step has no trustworthy payload for subsequent `previous` asserts.
                previous_result = None;
            }
        }
    }

    if !failed_step_indices.is_empty() {
        let step_count = spec.steps.len();
        let completed_steps = step_count - failed_step_indices.len();
        let details = output::object(json!({
            "step_count": step_count,
            "completed_steps": completed_steps,
            "failed_step_indices": failed_step_indices,
            "results": results,
            "preflight": preflight_result,
        }));
        return Err(AppError::with_code(
            "BATCH_STEP_FAILED",
            format!(
                "{} of {step_count} batch steps failed",
                failed_step_indices.len()
            ),
            Some("Inspect error.details.results for each failed step's error.".to_string()),
            AppExitCode::ExecutionFailed,
            Some(details),
        ));
    }

    Ok(output::object(json!({
        "step_count": spec.steps.len(),
        "results": results,
        "preflight": preflight_result,
    })))
}

/// Python's `json.dumps(...)` (`ensure_ascii=True`).
fn dumps_ascii(value: &Value) -> String {
    let raw = output::dumps(value);
    if raw.is_ascii() {
        return raw;
    }
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            use std::fmt::Write;
            let code = c as u32;
            if code <= 0xffff {
                let _ = write!(&mut out, "\\u{code:04x}");
            } else {
                let u = code - 0x10000;
                let hi = 0xd800 + (u >> 10);
                let lo = 0xdc00 + (u & 0x3ff);
                let _ = write!(&mut out, "\\u{hi:04x}\\u{lo:04x}");
            }
        }
    }
    out
}

fn emit_stream_line(request_id: Option<&str>, ok: bool, result: Value, error: Option<Value>) {
    let payload = json!({
        "id": request_id,
        "ok": ok,
        "result": result,
        "error": error,
    });
    let line = dumps_ascii(&payload);
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn process_stream_line(
    line: &str,
    line_number: usize,
    runtime: &Runtime,
    client: &mut AbletonClient,
    continue_on_error: bool,
) -> (Option<String>, Result<Map<String, Value>, AppError>) {
    let payload: Value = match serde_json::from_str(line) {
        Ok(val) => val,
        Err(err) => {
            return (
                None,
                Err(AppError::invalid_argument(
                    format!(
                        "line {line_number} must be valid JSON: {}",
                        py_json_decode_msg(&err)
                    ),
                    "Use one JSON object per line: {'id': 'optional', 'steps': [{...}]}",
                )),
            );
        }
    };

    let Some(root) = payload.as_object() else {
        return (
            None,
            Err(AppError::invalid_argument(
                format!("line {line_number} root must be an object"),
                "Use one JSON object per line: {'id': 'optional', 'steps': [{...}]}",
            )),
        );
    };

    let mut request_id: Option<String> = None;
    if let Some(raw_id) = root.get("id")
        && !raw_id.is_null()
    {
        let Some(id_str) = raw_id.as_str() else {
            return (
                None,
                Err(AppError::invalid_argument(
                    format!("line {line_number}.id must be a string"),
                    "Use a string id value or omit id.",
                )),
            );
        };
        match require_non_empty_string(
            "id",
            id_str,
            &format!("line {line_number}.id must be non-empty when provided."),
        ) {
            Ok(id) => request_id = Some(id),
            Err(Stop::Error(err)) => return (None, Err(*err)),
            Err(Stop::Fallback) => unreachable!("require_non_empty_string never falls back"),
        }
    }

    let source_name = format!("line {line_number}");
    let spec = match parse_batch_object(&payload, &source_name, false) {
        Ok(spec) => spec,
        Err(Stop::Error(err)) => return (request_id, Err(*err)),
        Err(Stop::Fallback) => unreachable!("stream parsing disables Stop::Fallback"),
    };

    let result = execute_batch_spec(runtime, client, &spec, continue_on_error);
    (request_id, result)
}

pub fn execute(command: &Batch, runtime: &Runtime) -> Option<std::process::ExitCode> {
    match command {
        Batch::Run {
            steps_file,
            steps_json,
            steps_stdin,
            continue_on_error,
        } => {
            let args = json!({
                "steps_file": steps_file,
                "steps_json": steps_json,
                "steps_stdin": steps_stdin,
                "continue_on_error": continue_on_error,
            });
            execute_command(runtime, "batch run", args, || {
                let selected_sources = usize::from(steps_file.is_some())
                    + usize::from(steps_json.is_some())
                    + usize::from(*steps_stdin);
                if selected_sources != 1 {
                    return Err(AppError::invalid_argument(
                        "Exactly one of --steps-file, --steps-json, or --steps-stdin must be provided",
                        "Choose exactly one batch input source.",
                    )
                    .into());
                }

                let spec = if let Some(path) = steps_file.as_deref() {
                    let bytes = fs::read(path).map_err(|_| {
                        AppError::invalid_argument(
                            format!("steps file could not be read: {}", pystr::path_str(path)),
                            "Pass a readable UTF-8 JSON file path for --steps-file.",
                        )
                    })?;
                    let raw = String::from_utf8(bytes).map_err(|_| {
                        AppError::invalid_argument(
                            format!("steps file is not valid UTF-8: {}", pystr::path_str(path)),
                            "Pass a readable UTF-8 JSON file path for --steps-file.",
                        )
                    })?;
                    parse_batch_payload(&raw, "steps file")?
                } else if let Some(raw) = steps_json.as_deref() {
                    parse_batch_payload(raw, "steps json")?
                } else {
                    let mut buf = Vec::new();
                    if io::stdin().read_to_end(&mut buf).is_err() {
                        return Err(internal_error());
                    }
                    let Ok(raw) = std::str::from_utf8(&buf) else {
                        return Err(AppError::invalid_argument(
                            "steps stdin must be valid UTF-8 JSON",
                            "Provide a valid JSON object or array.",
                        )
                        .into());
                    };
                    parse_batch_payload(raw, "steps stdin")?
                };

                let mut client = runtime.client()?;
                let result = execute_batch_spec(runtime, &mut client, &spec, *continue_on_error)?;
                Ok(Executed {
                    result,
                    human: None,
                })
            })
        }
        Batch::Stream { continue_on_error } => {
            let args = json!({ "continue_on_error": continue_on_error });
            if runtime.plan
                || runtime.dry_run
                || (runtime.require_confirmation && !runtime.confirm_destructive)
            {
                return execute_command(runtime, "batch stream", args, || {
                    Ok(Executed {
                        result: Map::new(),
                        human: None,
                    })
                });
            }

            let mut client = match runtime.client() {
                Ok(client) => client,
                Err(err) => {
                    return execute_command(runtime, "batch stream", args, || Err(err.into()));
                }
            };

            let stdin = io::stdin();
            let mut reader = stdin.lock();
            let mut raw_line = Vec::new();
            let mut line_number: usize = 0;
            loop {
                raw_line.clear();
                let bytes_read = match reader.read_until(b'\n', &mut raw_line) {
                    Ok(n) => n,
                    Err(err) => {
                        // Ending with exit 0 here would claim every input line was processed.
                        let error = AppError::with_code(
                            "BATCH_STREAM_READ_FAILED",
                            format!("failed to read stdin after line {line_number}: {err}"),
                            Some("Check the process feeding stdin.".to_string()),
                            AppExitCode::ExecutionFailed,
                            None,
                        );
                        emit_stream_line(None, false, Value::Null, Some(error.to_payload()));
                        return Some(std::process::ExitCode::from(
                            AppExitCode::ExecutionFailed as u8,
                        ));
                    }
                };
                if bytes_read == 0 {
                    break;
                }
                line_number += 1;
                let Ok(text) = std::str::from_utf8(&raw_line) else {
                    let error = AppError::invalid_argument(
                        format!("line {line_number} must be valid UTF-8"),
                        "Send UTF-8 encoded JSON, one object per line.",
                    );
                    emit_stream_line(None, false, Value::Null, Some(error.to_payload()));
                    continue;
                };
                let line = pystr::strip(text);
                if line.is_empty() {
                    continue;
                }
                let (request_id, res) = process_stream_line(
                    line,
                    line_number,
                    runtime,
                    &mut client,
                    *continue_on_error,
                );
                match res {
                    Ok(result) => {
                        emit_stream_line(request_id.as_deref(), true, Value::Object(result), None);
                    }
                    Err(err) => {
                        emit_stream_line(
                            request_id.as_deref(),
                            false,
                            Value::Null,
                            Some(err.to_payload()),
                        );
                    }
                }
            }
            Some(std::process::ExitCode::SUCCESS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_accepts_documented_batch_forms() {
        assert!(matches!(
            parse(&words("run --steps-file ./steps.json")),
            Some(Batch::Run {
                steps_file: Some(_),
                steps_json: None,
                steps_stdin: false,
                continue_on_error: false
            })
        ));
        assert!(matches!(
            parse(&words("run --continue-on-error --steps-json={}")),
            Some(Batch::Run {
                steps_file: None,
                steps_json: Some(_),
                steps_stdin: false,
                continue_on_error: true
            })
        ));
        assert!(matches!(
            parse(&words("run --steps-stdin")),
            Some(Batch::Run {
                steps_stdin: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("stream")),
            Some(Batch::Stream {
                continue_on_error: false
            })
        ));
        assert!(matches!(
            parse(&words("stream --continue-on-error")),
            Some(Batch::Stream {
                continue_on_error: true
            })
        ));
    }

    #[test]
    fn parse_leaves_unknown_help_and_usage_errors_to_original() {
        for line in [
            "",
            "--help",
            "run --help",
            "stream --help",
            "run --steps-file",
            "run --steps-file a --steps-file b",
            "run --steps-stdin=true",
            "run extra",
            "stream extra",
            "stream --unknown",
            "unknown",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }

    #[test]
    fn parse_batch_payload_validates_schema_and_falls_back_on_bad_json() {
        assert!(matches!(
            parse_batch_payload("{", "steps json"),
            Err(Stop::Fallback)
        ));
        assert!(matches!(
            parse_batch_payload("[]", "steps json"),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT" && e.message == "steps json root must be an object"
        ));
        assert!(matches!(
            parse_batch_payload("{\"steps\": []}", "steps json"),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT" && e.message == "steps must not be empty"
        ));
        assert!(matches!(
            parse_batch_payload("{\"steps\": [{\"name\": \"  \"}]}", "steps json"),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT" && e.message == "name must not be empty"
        ));
        assert!(matches!(
            parse_batch_payload(
                "{\"steps\": [{\"name\": \"ping\", \"retry\": {\"max_attempts\": 0}}]}",
                "steps json"
            ),
            Err(Stop::Error(e)) if e.message == "steps[0].retry.max_attempts must be an integer >= 1"
        ));
        assert!(matches!(
            parse_batch_payload(
                "{\"steps\": [{\"name\": \"ping\", \"assert\": {\"path\": \"ok\", \"op\": \"bad\", \"value\": true}}]}",
                "steps json"
            ),
            Err(Stop::Error(e)) if e.message == "steps[0].assert[0].op must be one of: eq, gt, gte, lt, lte, ne"
        ));
    }

    #[test]
    fn parse_batch_payload_normalizes_defaults() {
        let spec = parse_batch_payload(
            r#"{"preflight": true, "steps": [{"name": " song_info ", "retry": {}, "assert": {"path": "tempo", "op": "gte", "value": 120}}]}"#,
            "steps json",
        )
        .ok()
        .unwrap();
        assert!(spec.preflight.is_some());
        assert_eq!(spec.steps.len(), 1);
        let step = &spec.steps[0];
        assert_eq!(step.name, "song_info");
        let retry = step.retry.as_ref().unwrap();
        assert_eq!(retry.max_attempts, 1);
        assert_eq!(retry.backoff_ms, 0);
        assert!(retry.on.contains("REMOTE_BUSY"));
        assert_eq!(step.asserts[0].source, "previous");
    }

    #[test]
    fn assertions_match_python_numeric_and_type_rules() {
        let payload = json!({"tempo": 120.0, "tracks": [{"name": "Bass"}], "flag": true});
        let cond_ok = AssertCondition {
            source: "current".to_string(),
            path: "tempo".to_string(),
            op: "eq".to_string(),
            value: json!(120),
        };
        assert!(evaluate_assertions(0, "current", &[cond_ok], Some(&payload)).is_ok());

        let cond_nested = AssertCondition {
            source: "current".to_string(),
            path: "tracks.0.name".to_string(),
            op: "eq".to_string(),
            value: json!("Bass"),
        };
        assert!(evaluate_assertions(0, "current", &[cond_nested], Some(&payload)).is_ok());

        let cond_type_err = AssertCondition {
            source: "current".to_string(),
            path: "tracks.0.name".to_string(),
            op: "gt".to_string(),
            value: json!(10),
        };
        let err = evaluate_assertions(0, "current", &[cond_type_err], Some(&payload)).unwrap_err();
        assert_eq!(err.code, "BATCH_ASSERT_FAILED");
        let details = err.details.unwrap();
        assert_eq!(
            details["reason"],
            json!("type mismatch: '>' not supported between instances of 'str' and 'int'")
        );
    }

    #[test]
    fn dumps_ascii_escapes_non_ascii_like_python() {
        let val = json!({"msg": "héllo\n"});
        assert_eq!(dumps_ascii(&val), "{\"msg\": \"h\\u00e9llo\\n\"}");
    }
}
