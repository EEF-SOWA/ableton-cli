//! Shared pieces of the remote command groups (Wave 5): argument parsing that mirrors typer,
//! validation helpers, meter sampling, and Python-style values read from remote results.

use std::cell::Cell;
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::commands::Executed;
use crate::errors::{AppError, ExitCode, Stop};
use crate::pystr::{self, IntParse};

/// Whether click would read `text` as an option: a leading `-` before any `--`.
pub fn is_option_like(text: &str) -> bool {
    text.starts_with('-') && !DASH_TEXT_ALLOWED.get()
}

/// A positional float argument as typer's `float` accepts it; see `parse_signed_float_arg`.
pub fn parse_float_arg(text: &str) -> Option<f64> {
    if is_option_like(text) {
        return None;
    }
    parse_signed_float_arg(text)
}

/// Like `parse_float_arg`, but also accepts a leading `-` (for option values, arguments after `--`
/// or in `ignore_unknown_options` commands). Takes what `float()` does, except `nan` and `inf`.
pub fn parse_signed_float_arg(text: &str) -> Option<f64> {
    let trimmed = pystr::strip(text);
    // `float()` allows an underscore only between two digits.
    let mut parts = trimmed.split('_').peekable();
    while let Some(part) = parts.next() {
        if let Some(next) = parts.peek()
            && !(part.ends_with(|c: char| c.is_ascii_digit())
                && next.starts_with(|c: char| c.is_ascii_digit()))
        {
            return None;
        }
    }
    let value: f64 = trimmed.replace('_', "").parse().ok()?;
    value.is_finite().then_some(value)
}

/// An int argument as click's `INT` accepts it, within i64. A leading `-` needs `allow_negative`
/// or a preceding `--`.
pub fn parse_int_arg(text: &str, allow_negative: bool) -> Option<i64> {
    if !allow_negative && is_option_like(text) {
        return None;
    }
    match pystr::parse_int(text) {
        IntParse::Value(value) => Some(value),
        IntParse::Invalid | IntParse::Unsupported => None,
    }
}

/// A bool argument as click's `BOOL` type accepts it (lowercase spellings only).
pub fn parse_bool_arg(text: &str) -> Option<bool> {
    match text {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// `str.strip()`. Python also strips U+001C..U+001F, which Rust's `trim` does not, so text
/// holding them returns `None`.
pub fn py_strip(text: &str) -> Option<&str> {
    (!text.chars().any(|c| ('\u{1c}'..='\u{1f}').contains(&c))).then(|| text.trim())
}

/// A free-text positional argument whose `str.strip()` matches `pystr::strip`, excluding a leading
/// `-` that click would treat as an option.
pub fn parse_text_arg(text: &str) -> Option<String> {
    (!is_option_like(text)).then(|| text.to_string())
}

/// Set while parsing positionals that came after `--`, where click takes `-Intro` or `-1` as a
/// value, not an option.
pub fn allow_dash_text(allowed: bool) {
    DASH_TEXT_ALLOWED.set(allowed);
}

thread_local! {
    static DASH_TEXT_ALLOWED: Cell<bool> = const { Cell::new(false) };
}

/// `value >= 0` check of `_validation.require_non_negative`.
pub fn require_non_negative(name: &str, value: i64, hint: &str) -> Result<i64, Stop> {
    if value < 0 {
        return Err(
            AppError::invalid_argument(format!("{name} must be >= 0, got {value}"), hint).into(),
        );
    }
    Ok(value)
}

/// `_validation.require_non_empty_string`: returns the stripped value.
pub fn require_non_empty_string(name: &str, value: &str, hint: &str) -> Result<String, Stop> {
    let stripped = pystr::strip(value);
    if stripped.is_empty() {
        return Err(AppError::invalid_argument(format!("{name} must not be empty"), hint).into());
    }
    Ok(stripped.to_string())
}

/// `_validation.require_float_in_range`: enforces finite bounds matching Python float formatting.
pub fn require_float_in_range(
    name: &str,
    value: f64,
    minimum: f64,
    maximum: f64,
    hint: &str,
) -> Result<f64, Stop> {
    if !value.is_finite() {
        return Err(AppError::invalid_argument(
            format!("{name} must be finite, got {value}"),
            hint,
        )
        .into());
    }
    if value < minimum || value > maximum {
        return Err(AppError::invalid_argument(
            format!(
                "{name} must be between {} and {}, got {}",
                pystr::format_py_float(minimum),
                pystr::format_py_float(maximum),
                pystr::format_py_float(value),
            ),
            hint,
        )
        .into());
    }
    Ok(value)
}

/// `_validation.require_volume_value`: normalized volume in [0.0, 1.0].
pub fn require_volume_value(value: f64) -> Result<f64, Stop> {
    require_float_in_range(
        "value",
        value,
        0.0,
        1.0,
        "Use a normalized volume value such as 0.75.",
    )
}

/// `_validation.require_pan_value`: normalized panning in [-1.0, 1.0].
pub fn require_pan_value(value: f64) -> Result<f64, Stop> {
    require_float_in_range(
        "value",
        value,
        -1.0,
        1.0,
        "Use a normalized panning value such as -0.25.",
    )
}

/// `_validation.resolve_uri_or_path_target`: distinguishes `uri` (`:`) vs `path` (`/`).
pub fn resolve_uri_or_path_target(target: &str) -> Result<(Option<String>, Option<String>), Stop> {
    let parsed = require_non_empty_string("target", target, "Pass a non-empty target.")?;
    let first_colon = parsed.find(':');
    let first_slash = parsed.find('/');
    if let Some(colon) = first_colon
        && first_slash.is_none_or(|slash| colon < slash)
    {
        return Ok((Some(parsed), None));
    }
    if first_slash.is_some() {
        return Ok((None, Some(parsed)));
    }
    if first_colon.is_some() {
        return Ok((Some(parsed), None));
    }
    Err(AppError::invalid_argument(
        format!(
            "target must include '/' (path) or ':' (uri), got {}",
            pystr::repr_str(&parsed)
        ),
        "Use a browser path like instruments/Operator or URI like query:Synths#Operator.",
    )
    .into())
}

/// Splits `--name value` / `--name=value` pairs. Returns the raw value of each wanted option, in
/// `wanted` order. Anything else (positionals, unknown or repeated options, a missing value)
/// returns `None` so the original reports it.
pub fn parse_value_options(args: &[String], wanted: &[&str]) -> Option<Vec<Option<String>>> {
    let mut found: Vec<Option<String>> = vec![None; wanted.len()];
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let slot = wanted.iter().position(|w| *w == name)?;
        if found[slot].is_some() {
            return None;
        }
        found[slot] = Some(match inline {
            Some(value) => value,
            None => rest.next()?.clone(),
        });
    }
    Some(found)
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

/// Structured internal error for unhandled command failures.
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

pub fn executed(result: Map<String, Value>) -> Result<Executed, Stop> {
    Ok(Executed {
        result,
        human: None,
    })
}

const METER_CHANNELS: [&str; 3] = ["left", "right", "level"];
const MAX_SAMPLES: i64 = 1000;
const MAX_INTERVAL_MS: i64 = 10_000;

/// `--samples` / `--interval-ms` of the `* meter get` commands (defaults 1 and 50); `None` when
/// the original's parser would not simply accept them or a duplicate flag appears.
pub fn parse_meter_options(args: &[String]) -> Option<(i64, i64)> {
    let (mut samples, mut interval_ms) = (None, None);
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline) = match token.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (token.as_str(), None),
        };
        if !matches!(name, "--samples" | "--interval-ms") {
            return None;
        }
        let value = match inline {
            Some(value) => value,
            None => tokens.next()?.as_str(),
        };
        let IntParse::Value(number) = pystr::parse_int(value) else {
            return None;
        };
        if name == "--samples" {
            samples = Some(number);
        } else {
            interval_ms = Some(number);
        }
    }
    Some((samples.unwrap_or(1), interval_ms.unwrap_or(50)))
}

/// `sample_meter` in `meters.py`: validates sampling bounds first, then calls `read()` `samples`
/// times and reports peak/mean.
pub fn sample_meter(
    samples: i64,
    interval_ms: i64,
    mut read: impl FnMut() -> Result<Map<String, Value>, Stop>,
) -> Result<Map<String, Value>, Stop> {
    if !(1..=MAX_SAMPLES).contains(&samples) {
        return Err(AppError::invalid_argument(
            format!("samples must be in [1, {MAX_SAMPLES}], got {samples}"),
            "Use --samples 1 for one reading, or more to measure a window.",
        )
        .into());
    }
    if !(0..=MAX_INTERVAL_MS).contains(&interval_ms) {
        return Err(AppError::invalid_argument(
            format!("interval_ms must be in [0, {MAX_INTERVAL_MS}], got {interval_ms}"),
            "Use an --interval-ms such as 50.",
        )
        .into());
    }
    let mut readings = Vec::new();
    for index in 0..samples {
        if index > 0 {
            thread::sleep(Duration::from_millis(interval_ms as u64));
        }
        readings.push(read()?);
    }
    let last = readings.last().ok_or_else(internal_error)?;
    let mut result: Map<String, Value> = last
        .iter()
        .filter(|(key, _)| !METER_CHANNELS.contains(&key.as_str()) && *key != "is_playing")
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    result.insert("samples".into(), json!(samples));
    result.insert("interval_ms".into(), json!(interval_ms));
    let playing = last.get("is_playing").ok_or_else(internal_error)?;
    result.insert("is_playing".into(), json!(py_truthy(playing)));
    for channel in METER_CHANNELS {
        // Tracks with MIDI output have only `level`; their left/right stay null.
        if readings
            .iter()
            .any(|reading| reading.get(channel) == Some(&Value::Null))
        {
            result.insert(channel.into(), Value::Null);
            continue;
        }
        let mut values = Vec::new();
        for reading in &readings {
            let value = reading
                .get(channel)
                .and_then(Value::as_f64)
                .ok_or_else(internal_error)?;
            values.push(value);
        }
        let peak = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let mean = values.iter().sum::<f64>() / samples as f64;
        result.insert(channel.into(), json!({ "peak": peak, "mean": mean }));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn meter_channels_missing_on_midi_output_tracks_stay_null() {
        let mut levels = vec![0.2, 0.6].into_iter();
        let result = sample_meter(2, 0, || {
            let level = levels.next().unwrap();
            Ok(json!({"track": 2, "left": null, "right": null, "level": level, "is_playing": true})
                .as_object()
                .unwrap()
                .clone())
        })
        .unwrap_or_else(|_| panic!("sampling failed"));
        assert_eq!(result["left"], Value::Null);
        assert_eq!(result["right"], Value::Null);
        assert_eq!(result["level"]["peak"], json!(0.6));
    }

    #[test]
    fn dash_text_is_accepted_only_after_double_dash() {
        assert_eq!(parse_text_arg("-Intro"), None);
        allow_dash_text(true);
        assert_eq!(parse_text_arg("-Intro").as_deref(), Some("-Intro"));
        assert_eq!(parse_float_arg("-1.5"), Some(-1.5));
        assert_eq!(parse_int_arg("-1", false), Some(-1));
        allow_dash_text(false);
    }

    #[test]
    fn float_args_accept_finite_python_floats() {
        for (text, value) in [
            ("128", 128.0),
            ("32.", 32.0),
            (".5", 0.5),
            ("+1", 1.0),
            ("1e2", 100.0),
            ("1E-3", 1e-3),
            ("1_0.2_5", 10.25),
            ("0.00001", 1e-5),
            ("1234567890123456", 1234567890123456.0),
            (" 2 ", 2.0),
        ] {
            assert_eq!(parse_float_arg(text), Some(value), "{text:?}");
        }
        for text in [
            "", "-1", "nan", "inf", "-inf", "1e999", "1.2.3", ".", "_1", "1_", "1__0", "1_.5",
            "1e_5", "0x10",
        ] {
            assert_eq!(parse_float_arg(text), None, "{text:?}");
        }
        assert_eq!(parse_signed_float_arg("-0.25"), Some(-0.25));
        let zero = parse_signed_float_arg("-0.0").unwrap();
        assert!(zero == 0.0 && zero.is_sign_negative());
    }

    #[test]
    fn int_args_and_bool_args_follow_python() {
        assert_eq!(parse_int_arg("42", false), Some(42));
        assert_eq!(parse_int_arg("-1", false), None);
        assert_eq!(parse_int_arg("-1", true), Some(-1));
        assert_eq!(parse_int_arg("+1", false), Some(1));
        assert_eq!(parse_int_arg("1_000", false), Some(1000));
        for text in ["", "1.0", "1__0", "0x10", "99999999999999999999"] {
            assert_eq!(parse_int_arg(text, true), None, "{text:?}");
        }
        assert_eq!(parse_bool_arg("true"), Some(true));
        assert_eq!(parse_bool_arg("0"), Some(false));
        assert_eq!(parse_bool_arg("TRUE"), None);
        assert!(!py_truthy(&json!(0)) && !py_truthy(&json!(null)) && !py_truthy(&json!([])));
        assert!(py_truthy(&json!(1)) && py_truthy(&json!("x")) && py_truthy(&json!({"a": 1})));
    }

    #[test]
    fn volume_pan_and_target_validators_match_python() {
        assert_eq!(require_volume_value(0.75).ok(), Some(0.75));
        assert!(matches!(
            require_volume_value(1.5),
            Err(Stop::Error(e)) if e.message == "value must be between 0.0 and 1.0, got 1.5"
        ));
        assert_eq!(require_pan_value(-0.25).ok(), Some(-0.25));
        assert!(matches!(
            require_pan_value(-2.0),
            Err(Stop::Error(e)) if e.message == "value must be between -1.0 and 1.0, got -2.0"
        ));
        assert_eq!(
            resolve_uri_or_path_target("query:Synths#Operator").ok(),
            Some((Some("query:Synths#Operator".to_string()), None))
        );
        assert_eq!(
            resolve_uri_or_path_target("instruments/Drift").ok(),
            Some((None, Some("instruments/Drift".to_string())))
        );
        assert_eq!(
            resolve_uri_or_path_target("query:Plugins#VST3:a/b").ok(),
            Some((Some("query:Plugins#VST3:a/b".to_string()), None))
        );
        assert!(matches!(
            resolve_uri_or_path_target("Drift"),
            Err(Stop::Error(e)) if e.message == "target must include '/' (path) or ':' (uri), got 'Drift'"
        ));
    }
}
