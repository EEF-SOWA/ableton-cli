//! Shared MIDI note, filter, path, and envelope validators, as in `note_fields.py` and
//! `commands/_validation.py`.

use std::collections::BTreeSet;
use std::fs;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remote::require_non_empty_string;

#[derive(Clone, Copy)]
enum FieldKind {
    Int,
    Float,
    Bool,
}

struct NoteFieldSpec {
    name: &'static str,
    kind: FieldKind,
    required: bool,
    min: Option<f64>,
    max: Option<f64>,
    exclusive_min: bool,
    hint: &'static str,
}

const NOTE_FIELD_SPECS: &[NoteFieldSpec] = &[
    NoteFieldSpec {
        name: "pitch",
        kind: FieldKind::Int,
        required: true,
        min: Some(0.0),
        max: Some(127.0),
        exclusive_min: false,
        hint: "Use a valid MIDI pitch.",
    },
    NoteFieldSpec {
        name: "start_time",
        kind: FieldKind::Float,
        required: true,
        min: Some(0.0),
        max: None,
        exclusive_min: false,
        hint: "Use a non-negative note start time.",
    },
    NoteFieldSpec {
        name: "duration",
        kind: FieldKind::Float,
        required: true,
        min: Some(0.0),
        max: None,
        exclusive_min: true,
        hint: "Use a positive note duration.",
    },
    NoteFieldSpec {
        name: "velocity",
        kind: FieldKind::Int,
        required: true,
        min: Some(1.0),
        max: Some(127.0),
        exclusive_min: false,
        hint: "Use a valid MIDI velocity.",
    },
    NoteFieldSpec {
        name: "mute",
        kind: FieldKind::Bool,
        required: true,
        min: None,
        max: None,
        exclusive_min: false,
        hint: "Set mute to true or false.",
    },
    NoteFieldSpec {
        name: "probability",
        kind: FieldKind::Float,
        required: false,
        min: Some(0.0),
        max: Some(1.0),
        exclusive_min: false,
        hint: "Use a probability in [0.0, 1.0].",
    },
    NoteFieldSpec {
        name: "velocity_deviation",
        kind: FieldKind::Float,
        required: false,
        min: Some(-127.0),
        max: Some(127.0),
        exclusive_min: false,
        hint: "Use a velocity deviation in [-127, 127].",
    },
    NoteFieldSpec {
        name: "release_velocity",
        kind: FieldKind::Int,
        required: false,
        min: Some(0.0),
        max: Some(127.0),
        exclusive_min: false,
        hint: "Use a valid MIDI release velocity.",
    },
];

const CURVE_KEYS: &[&str] = &[
    "curve_control_1_x",
    "curve_control_1_y",
    "curve_control_2_x",
    "curve_control_2_y",
];

pub fn require_positive_float(name: &str, value: f64, hint: &str) -> Result<f64, Stop> {
    if !value.is_finite() {
        return Err(AppError::invalid_argument(
            format!("{name} must be finite, got {value}"),
            hint,
        )
        .into());
    }
    if value <= 0.0 {
        return Err(AppError::invalid_argument(
            format!("{name} must be > 0, got {}", pystr::format_py_float(value)),
            hint,
        )
        .into());
    }
    Ok(value)
}

pub fn require_non_negative_float(name: &str, value: f64, hint: &str) -> Result<f64, Stop> {
    if !value.is_finite() {
        return Err(AppError::invalid_argument(
            format!("{name} must be finite, got {value}"),
            hint,
        )
        .into());
    }
    if value < 0.0 {
        return Err(AppError::invalid_argument(
            format!("{name} must be >= 0, got {}", pystr::format_py_float(value)),
            hint,
        )
        .into());
    }
    Ok(value)
}

pub fn require_absolute_path(name: &str, value: &str, hint: &str) -> Result<String, Stop> {
    let parsed = require_non_empty_string(name, value, hint)?;
    if parsed.starts_with('\\') {
        return Err(Stop::Fallback);
    }
    let bytes = parsed.as_bytes();
    let is_win_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    if !parsed.starts_with('/') && !is_win_drive {
        return Err(AppError::invalid_argument(
            format!(
                "{name} must be an absolute path, got {}",
                pystr::repr_str(&parsed)
            ),
            hint,
        )
        .into());
    }
    Ok(parsed)
}

pub fn validate_clip_note_filters(
    start_time: Option<f64>,
    end_time: Option<f64>,
    pitch: Option<i64>,
) -> Result<Value, Stop> {
    if let Some(st) = start_time
        && st < 0.0
    {
        return Err(AppError::invalid_argument(
            format!(
                "start_time must be >= 0, got {}",
                pystr::format_py_float(st)
            ),
            "Use a non-negative --start-time value.",
        )
        .into());
    }
    if let Some(et) = end_time
        && et <= 0.0
    {
        return Err(AppError::invalid_argument(
            format!("end_time must be > 0, got {}", pystr::format_py_float(et)),
            "Use a positive --end-time value.",
        )
        .into());
    }
    if let (Some(st), Some(et)) = (start_time, end_time)
        && et <= st
    {
        return Err(AppError::invalid_argument(
            format!(
                "end_time must be greater than start_time (start={}, end={})",
                pystr::format_py_float(st),
                pystr::format_py_float(et)
            ),
            "Use a time range where --end-time is greater than --start-time.",
        )
        .into());
    }
    if let Some(p) = pitch
        && !(0..=127).contains(&p)
    {
        return Err(AppError::invalid_argument(
            format!("pitch must be between 0 and 127, got {p}"),
            "Use a valid MIDI pitch value.",
        )
        .into());
    }
    Ok(json!({
        "start_time": start_time,
        "end_time": end_time,
        "pitch": pitch,
    }))
}

fn py_sorted_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let sorted: BTreeSet<&str> = items.into_iter().collect();
    let rendered: Vec<String> = sorted.into_iter().map(pystr::repr_str).collect();
    format!("[{}]", rendered.join(", "))
}

fn format_note_bound(value: f64) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn validate_note_field_bounds(index: usize, spec: &NoteFieldSpec, value: f64) -> Result<(), Stop> {
    if let (Some(min), Some(max)) = (spec.min, spec.max) {
        if value < min || value > max {
            return Err(AppError::invalid_argument(
                format!(
                    "notes[{index}].{} must be between {} and {}",
                    spec.name,
                    format_note_bound(min),
                    format_note_bound(max)
                ),
                spec.hint,
            )
            .into());
        }
        return Ok(());
    }
    if let Some(min) = spec.min {
        if spec.exclusive_min {
            if value <= min {
                return Err(AppError::invalid_argument(
                    format!(
                        "notes[{index}].{} must be > {}",
                        spec.name,
                        format_note_bound(min)
                    ),
                    spec.hint,
                )
                .into());
            }
        } else if value < min {
            return Err(AppError::invalid_argument(
                format!(
                    "notes[{index}].{} must be >= {}",
                    spec.name,
                    format_note_bound(min)
                ),
                spec.hint,
            )
            .into());
        }
    }
    Ok(())
}

fn parse_note_field(
    index: usize,
    spec: &NoteFieldSpec,
    item: &Map<String, Value>,
) -> Result<Value, Stop> {
    let raw = &item[spec.name];
    match spec.kind {
        FieldKind::Bool => {
            let Some(flag) = raw.as_bool() else {
                return Err(AppError::invalid_argument(
                    format!("notes[{index}].{} must be boolean", spec.name),
                    spec.hint,
                )
                .into());
            };
            Ok(json!(flag))
        }
        FieldKind::Int => {
            if raw.is_boolean() {
                return Err(Stop::Fallback);
            }
            let Some(num) = raw.as_i64() else {
                return Err(AppError::invalid_argument(
                    format!("notes[].{} must be an integer", spec.name),
                    "Use numeric values for pitch and velocity.",
                )
                .into());
            };
            validate_note_field_bounds(index, spec, num as f64)?;
            Ok(json!(num))
        }
        FieldKind::Float => {
            if raw.is_boolean() {
                return Err(Stop::Fallback);
            }
            let Some(num) = py_json_f64(raw) else {
                return Err(AppError::invalid_argument(
                    format!("notes[].{} must be a number", spec.name),
                    "Use numeric values for note timing fields.",
                )
                .into());
            };
            validate_note_field_bounds(index, spec, num)?;
            // shortcut: Python sends a NaN or infinity that passes the bounds on to Live, but a JSON
            // value here cannot hold one; refused until the request encoder can write it.
            if !num.is_finite() {
                return Err(AppError::invalid_argument(
                    format!("notes[{index}].{} must be finite", spec.name),
                    spec.hint,
                )
                .into());
            }
            Ok(json!(num))
        }
    }
}

fn is_allowed_key(key: &str) -> bool {
    NOTE_FIELD_SPECS.iter().any(|s| s.name == key)
}

fn validate_full_note_keys(index: usize, item: &Map<String, Value>) -> Result<(), Stop> {
    let missing = NOTE_FIELD_SPECS
        .iter()
        .any(|s| s.required && !item.contains_key(s.name));
    let unknown = item.keys().any(|k| !is_allowed_key(k));
    if missing || unknown {
        let req = py_sorted_list(
            NOTE_FIELD_SPECS
                .iter()
                .filter(|s| s.required)
                .map(|s| s.name),
        );
        let opt = py_sorted_list(
            NOTE_FIELD_SPECS
                .iter()
                .filter(|s| !s.required)
                .map(|s| s.name),
        );
        return Err(AppError::invalid_argument(
            format!(
                "notes[{index}] must include {req} and may only add optional fields from {opt}"
            ),
            "Provide all required note fields; only supported optional fields are allowed.",
        )
        .into());
    }
    Ok(())
}

pub fn parse_notes_json(notes_json: &str) -> Result<Vec<Value>, Stop> {
    let Value::Array(items) = py_json_loads(notes_json).map_err(|msg| {
        AppError::invalid_argument(
            format!("notes_json must be valid JSON: {msg}"),
            "Pass a JSON array like '[{\"pitch\":60,...}]'.",
        )
    })?
    else {
        return Err(AppError::invalid_argument(
            "notes_json must decode to an array",
            "Pass a JSON array of note objects.",
        )
        .into());
    };
    let mut sanitized = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(AppError::invalid_argument(
                format!("notes[{index}] must be an object"),
                "Each note must include pitch/start_time/duration/velocity/mute.",
            )
            .into());
        };
        validate_full_note_keys(index, obj)?;
        let mut parsed_note = Map::new();
        for spec in NOTE_FIELD_SPECS {
            if obj.contains_key(spec.name) {
                parsed_note.insert(spec.name.into(), parse_note_field(index, spec, obj)?);
            }
        }
        sanitized.push(Value::Object(parsed_note));
    }
    Ok(sanitized)
}

pub fn parse_partial_notes_json(notes_json: &str) -> Result<Vec<Value>, Stop> {
    let Value::Array(items) = py_json_loads(notes_json).map_err(|msg| {
        AppError::invalid_argument(
            format!("notes_json must be valid JSON: {msg}"),
            "Pass a JSON array like '[{\"note_id\":3,\"velocity\":90}]'.",
        )
    })?
    else {
        return Err(AppError::invalid_argument(
            "notes_json must decode to an array",
            "Pass a JSON array of note update objects.",
        )
        .into());
    };
    let all_fields = py_sorted_list(NOTE_FIELD_SPECS.iter().map(|s| s.name));
    let mut sanitized = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(AppError::invalid_argument(
                format!("notes[{index}] must be an object"),
                "Each note update must include note_id and at least one editable field.",
            )
            .into());
        };
        let Some(raw_note_id) = obj.get("note_id") else {
            return Err(AppError::invalid_argument(
                format!("notes[{index}] must include note_id"),
                "Provide note_id from 'clip notes get' for each note to update.",
            )
            .into());
        };
        let unknown: Vec<&str> = obj
            .keys()
            .map(String::as_str)
            .filter(|&k| k != "note_id" && !is_allowed_key(k))
            .collect();
        if !unknown.is_empty() {
            return Err(AppError::invalid_argument(
                format!(
                    "notes[{index}] has unsupported fields: {}",
                    py_sorted_list(unknown)
                ),
                &format!("Use only note_id and fields from {all_fields}."),
            )
            .into());
        }
        let has_editable = obj.keys().any(|k| k != "note_id");
        if !has_editable {
            return Err(AppError::invalid_argument(
                format!("notes[{index}] must include at least one editable field besides note_id"),
                &format!("Provide one or more fields from {all_fields}."),
            )
            .into());
        }
        let note_id = match raw_note_id.as_i64() {
            Some(id) if !raw_note_id.is_boolean() => {
                if id < 0 {
                    return Err(AppError::invalid_argument(
                        format!("notes[{index}].note_id must be >= 0"),
                        "Use a non-negative note_id.",
                    )
                    .into());
                }
                id
            }
            _ => {
                return Err(AppError::invalid_argument(
                    format!("notes[{index}].note_id must be an integer"),
                    "Use an integer note_id from 'clip notes get'.",
                )
                .into());
            }
        };
        let mut parsed_note = Map::new();
        parsed_note.insert("note_id".into(), json!(note_id));
        for spec in NOTE_FIELD_SPECS {
            if obj.contains_key(spec.name) {
                parsed_note.insert(spec.name.into(), parse_note_field(index, spec, obj)?);
            }
        }
        sanitized.push(Value::Object(parsed_note));
    }
    Ok(sanitized)
}

pub fn parse_notes_input(
    notes_json: Option<&str>,
    notes_file: Option<&str>,
    partial: bool,
) -> Result<Vec<Value>, Stop> {
    if notes_json.is_some() && notes_file.is_some() {
        return Err(AppError::invalid_argument(
            "--notes-json and --notes-file are mutually exclusive",
            "Pass exactly one of --notes-json or --notes-file.",
        )
        .into());
    }
    if notes_json.is_none() && notes_file.is_none() {
        return Err(AppError::invalid_argument(
            "Exactly one of --notes-json or --notes-file must be provided",
            "Pass note data via --notes-json or --notes-file.",
        )
        .into());
    }
    let payload = match (notes_json, notes_file) {
        (Some(raw), _) => raw.to_string(),
        (None, Some(path)) => fs::read_to_string(path).map_err(|_| {
            AppError::invalid_argument(
                format!("notes_file could not be read: {}", pystr::path_str(path)),
                "Pass a readable UTF-8 JSON file path for --notes-file.",
            )
        })?,
        _ => unreachable!(),
    };
    if partial {
        parse_partial_notes_json(&payload)
    } else {
        parse_notes_json(&payload)
    }
}

pub fn require_mutually_exclusive_note_sources(
    notes_json: Option<&str>,
    notes_file: Option<&str>,
    pattern: Option<&str>,
) -> Result<(), Stop> {
    let mut provided = Vec::new();
    if notes_json.is_some() {
        provided.push("--notes-json");
    }
    if notes_file.is_some() {
        provided.push("--notes-file");
    }
    if pattern.is_some() {
        provided.push("--pattern");
    }
    if provided.len() > 1 {
        return Err(AppError::invalid_argument(
            format!("{} are mutually exclusive", provided.join(" and ")),
            "Pass exactly one of --notes-json, --notes-file, or --pattern.",
        )
        .into());
    }
    Ok(())
}

/// Number literals standing in for Python's `NaN`, `Infinity` and `-Infinity`, which serde_json
/// rejects; `-Infinity` comes first so its sign is not read on its own.
// shortcut: a literal equal to a sentinel also reads as non-finite; parse non-finite JSON natively
// if such tiny subnormals ever show up in real input.
const NON_FINITE: [(&str, &str, f64); 3] = [
    ("-Infinity", "-1e-323", f64::NEG_INFINITY),
    ("Infinity", "1e-323", f64::INFINITY),
    ("NaN", "5e-324", f64::NAN),
];

/// `json.loads`: Python's non-finite literals are accepted, and a failure is `JSONDecodeError.msg`.
pub(crate) fn py_json_loads(raw: &str) -> Result<Value, String> {
    let mut text = String::with_capacity(raw.len());
    let (mut in_string, mut escaped) = (false, false);
    let mut rest = raw;
    while let Some(ch) = rest.chars().next() {
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
        } else if ch == '"' {
            in_string = true;
        } else if let Some((token, sentinel, _)) = NON_FINITE
            .iter()
            .find(|(token, ..)| rest.starts_with(token))
        {
            // The space keeps a digit before the token from merging into the sentinel.
            text.push(' ');
            text.push_str(sentinel);
            rest = &rest[token.len()..];
            continue;
        }
        text.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    serde_json::from_str(&text).map_err(|err| py_json_decode_msg(&text, &err))
}

/// `float(value)` of a number from `py_json_loads`, with the sentinels read back.
pub(crate) fn py_json_f64(value: &Value) -> Option<f64> {
    let number = value.as_f64()?;
    Some(
        NON_FINITE
            .iter()
            .find(|(_, sentinel, _)| {
                value.is_f64() && serde_json::from_str::<f64>(sentinel).ok() == Some(number)
            })
            .map_or(number, |(.., real)| *real),
    )
}

/// `json.JSONDecodeError.msg` for a serde error.
// shortcut: unclosed objects/arrays use the last character only; Python tracks the parser state.
pub(crate) fn py_json_decode_msg(raw: &str, err: &serde_json::Error) -> String {
    let text = err.to_string();
    let text = text.split(" at line ").next().unwrap_or_default();
    let last = raw.trim_end().chars().last();
    let msg = match text {
        // A bare sign, as in `-NaN`, is where Python stops expecting a value.
        "expected value" | "expected ident" | "EOF while parsing a value" | "invalid number" => {
            "Expecting value"
        }
        "EOF while parsing a string" => "Unterminated string starting at",
        "trailing characters" => "Extra data",
        "trailing comma" => {
            let line = raw.lines().nth(err.line().saturating_sub(1)).unwrap_or("");
            match line.chars().nth(err.column().saturating_sub(1)) {
                Some(']') => "Illegal trailing comma before end of array",
                _ => "Illegal trailing comma before end of object",
            }
        }
        "key must be a string" => "Expecting property name enclosed in double quotes",
        "EOF while parsing an object" => match last {
            Some('{' | ',') => "Expecting property name enclosed in double quotes",
            _ => "Expecting ',' delimiter",
        },
        "EOF while parsing a list" => match last {
            Some('[' | ',') => "Expecting value",
            _ => "Expecting ',' delimiter",
        },
        "expected `,` or `]`" | "expected `,` or `}`" => "Expecting ',' delimiter",
        "expected `:`" => "Expecting ':' delimiter",
        "invalid escape" => "Invalid \\escape",
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            "Invalid control character at"
        }
        other => other,
    };
    msg.to_string()
}

pub fn parse_envelope_points_json(
    points_json: &str,
    allow_curve: bool,
) -> Result<Vec<Value>, Stop> {
    let decoded = py_json_loads(points_json).map_err(|msg| {
        AppError::invalid_argument(
            format!("points_json must be valid JSON: {msg}"),
            "Pass a JSON array like '[{\"time\":0.0,\"value\":0.5}]'.",
        )
    })?;
    let Value::Array(items) = decoded else {
        return Err(AppError::invalid_argument(
            "points_json must decode to a non-empty array",
            "Pass a JSON array of {time, value} objects.",
        )
        .into());
    };
    if items.is_empty() {
        return Err(AppError::invalid_argument(
            "points_json must decode to a non-empty array",
            "Pass a JSON array of {time, value} objects.",
        )
        .into());
    }
    let mut parsed = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(AppError::invalid_argument(
                format!("points[{index}] must be an object with 'time' and 'value'"),
                "Each point must be {\"time\": <number>, \"value\": <number>}.",
            )
            .into());
        };
        if !obj.contains_key("time") || !obj.contains_key("value") {
            return Err(AppError::invalid_argument(
                format!("points[{index}] must be an object with 'time' and 'value'"),
                "Each point must be {\"time\": <number>, \"value\": <number>}.",
            )
            .into());
        }
        let extra: BTreeSet<&str> = obj
            .keys()
            .map(String::as_str)
            .filter(|k| *k != "time" && *k != "value" && !(allow_curve && CURVE_KEYS.contains(k)))
            .collect();
        if !extra.is_empty() {
            let joined = extra.into_iter().collect::<Vec<_>>().join(", ");
            let hint = if allow_curve {
                "Pass only 'time', 'value' and optional curve_control_* keys."
            } else {
                "Pass only 'time', 'value'."
            };
            return Err(AppError::invalid_argument(
                format!("points[{index}] has unexpected keys: {joined}"),
                hint,
            )
            .into());
        }
        let mut point = Map::new();
        for &key in ["time", "value"].iter().chain(CURVE_KEYS.iter()) {
            let Some(raw) = obj.get(key) else {
                continue;
            };
            let Some(value) = py_json_f64(raw).filter(|_| !raw.is_boolean()) else {
                return Err(AppError::invalid_argument(
                    format!("points[{index}] {key} must be a number"),
                    "Use numeric fields.",
                )
                .into());
            };
            if !value.is_finite() {
                return Err(AppError::invalid_argument(
                    format!("points[{index}] {key} must be finite"),
                    "Use finite numeric fields.",
                )
                .into());
            }
            point.insert(key.into(), json!(value));
        }
        parsed.push(Value::Object(point));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_decode_messages_match_python() {
        for (raw, msg) in [
            ("", "Expecting value"),
            ("nope", "Expecting value"),
            ("[", "Expecting value"),
            ("[1,", "Expecting value"),
            ("[1", "Expecting ',' delimiter"),
            ("[1 2]", "Expecting ',' delimiter"),
            ("{", "Expecting property name enclosed in double quotes"),
            ("{1:2}", "Expecting property name enclosed in double quotes"),
            ("{\"a\" 1}", "Expecting ':' delimiter"),
            ("{\"a\":1 \"b\"}", "Expecting ',' delimiter"),
            ("[1,]", "Illegal trailing comma before end of array"),
            ("{\"a\":1,}", "Illegal trailing comma before end of object"),
            ("\"abc", "Unterminated string starting at"),
            ("[] x", "Extra data"),
            ("[\"a\\q\"]", "Invalid \\escape"),
            ("[\"a\u{1}\"]", "Invalid control character at"),
        ] {
            assert_eq!(py_json_loads(raw).err().as_deref(), Some(msg), "{raw:?}");
        }
        match parse_envelope_points_json("[1,]", true) {
            Err(Stop::Error(error)) => assert_eq!(
                error.message,
                "points_json must be valid JSON: Illegal trailing comma before end of array"
            ),
            _ => panic!("expected INVALID_ARGUMENT"),
        }
    }

    fn error_message(result: Result<Vec<Value>, Stop>) -> String {
        match result {
            Err(Stop::Error(error)) => error.message,
            _ => panic!("expected an error"),
        }
    }

    #[test]
    fn non_finite_json_literals_decode_like_python() {
        let value = py_json_loads(r#"[NaN, Infinity, -Infinity, "NaN", 1.5]"#)
            .ok()
            .unwrap();
        let items = value.as_array().unwrap();
        assert!(py_json_f64(&items[0]).unwrap().is_nan());
        assert_eq!(py_json_f64(&items[1]), Some(f64::INFINITY));
        assert_eq!(py_json_f64(&items[2]), Some(f64::NEG_INFINITY));
        assert_eq!(items[3], json!("NaN"));
        assert_eq!(py_json_f64(&items[4]), Some(1.5));
        for item in &items[5..] {
            assert_eq!(py_json_f64(item), Some(0.0));
        }
        for (raw, msg) in [
            ("[NaN, nope]", "Expecting value"),
            (
                "{NaN: 1}",
                "Expecting property name enclosed in double quotes",
            ),
            ("[-NaN]", "Expecting value"),
            ("[+Infinity]", "Expecting value"),
            ("[1NaN]", "Expecting ',' delimiter"),
            ("[nan]", "Expecting value"),
            ("[-]", "Expecting value"),
        ] {
            assert_eq!(py_json_loads(raw).err().as_deref(), Some(msg), "{raw:?}");
        }

        let note = |field: &str, value: &str| {
            let mut fields = vec![
                ("pitch", "60"),
                ("start_time", "0"),
                ("duration", "1"),
                ("velocity", "100"),
                ("mute", "false"),
            ];
            match fields.iter_mut().find(|(name, _)| *name == field) {
                Some(entry) => entry.1 = value,
                None => fields.push((field, value)),
            }
            let body: Vec<String> = fields.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
            format!("[{{{}}}]", body.join(","))
        };
        for (field, value, message) in [
            (
                "start_time",
                "-Infinity",
                "notes[0].start_time must be >= 0",
            ),
            ("duration", "-Infinity", "notes[0].duration must be > 0"),
            ("pitch", "NaN", "notes[].pitch must be an integer"),
            (
                "velocity",
                "Infinity",
                "notes[].velocity must be an integer",
            ),
            (
                "probability",
                "Infinity",
                "notes[0].probability must be between 0 and 1",
            ),
            // Python passes these bounds and sends the value to Live; see the shortcut.
            ("start_time", "NaN", "notes[0].start_time must be finite"),
            ("duration", "Infinity", "notes[0].duration must be finite"),
        ] {
            assert_eq!(
                error_message(parse_notes_json(&note(field, value))),
                message,
                "{field}"
            );
        }
        for (raw, message) in [
            ("[1,", "notes_json must be valid JSON: Expecting value"),
            (
                r#"[{"note_id":NaN,"velocity":90}]"#,
                "notes[0].note_id must be an integer",
            ),
            (
                r#"[{"note_id":1,"start_time":-Infinity}]"#,
                "notes[0].start_time must be >= 0",
            ),
        ] {
            assert_eq!(
                error_message(parse_partial_notes_json(raw)),
                message,
                "{raw}"
            );
        }
        match parse_partial_notes_json("[1,") {
            Err(Stop::Error(error)) => assert_eq!(
                error.hint.as_deref(),
                Some(r#"Pass a JSON array like '[{"note_id":3,"velocity":90}]'."#)
            ),
            _ => panic!("expected INVALID_ARGUMENT"),
        }
        assert_eq!(
            error_message(parse_notes_json("")),
            "notes_json must be valid JSON: Expecting value"
        );
        for (raw, message) in [
            (
                r#"[{"time":NaN,"value":0}]"#,
                "points[0] time must be finite",
            ),
            (
                r#"[{"time":0,"value":-Infinity}]"#,
                "points[0] value must be finite",
            ),
        ] {
            assert_eq!(
                error_message(parse_envelope_points_json(raw, false)),
                message
            );
        }
    }

    #[test]
    fn notes_json_validates_required_and_optional_fields() {
        let valid = r#"[{"pitch":60,"start_time":0,"duration":0.5,"velocity":100,"mute":false,"probability":0.8}]"#;
        let parsed = parse_notes_json(valid).ok().unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0]["pitch"], 60);
        assert_eq!(parsed[0]["start_time"], 0.0);

        let missing = r#"[{"pitch":60,"start_time":0,"duration":0.5,"velocity":100}]"#;
        match parse_notes_json(missing) {
            Err(Stop::Error(e)) => assert!(e.message.contains("notes[0] must include ['duration'")),
            _ => panic!("expected missing key error"),
        }

        let partial = r#"[{"note_id":3,"velocity":90}]"#;
        assert_eq!(
            parse_partial_notes_json(partial).ok().unwrap()[0]["note_id"],
            3
        );
    }

    #[test]
    fn filters_paths_and_envelopes_match_python() {
        assert_eq!(
            validate_clip_note_filters(Some(0.0), Some(4.0), Some(60))
                .ok()
                .unwrap(),
            json!({"start_time": 0.0, "end_time": 4.0, "pitch": 60})
        );
        assert!(matches!(
            validate_clip_note_filters(Some(4.0), Some(2.0), None),
            Err(Stop::Error(e)) if e.message == "end_time must be greater than start_time (start=4.0, end=2.0)"
        ));
        assert!(require_absolute_path("path", "/tmp/a.wav", "h").is_ok());
        assert!(require_absolute_path("path", "rel/a.wav", "h").is_err());

        let env =
            parse_envelope_points_json(r#"[{"time":0,"value":0.5,"curve_control_1_x":0.2}]"#, true)
                .ok()
                .unwrap();
        assert_eq!(env[0]["time"], 0.0);
        assert!(
            parse_envelope_points_json(
                r#"[{"time":0,"value":0.5,"curve_control_1_x":0.2}]"#,
                false
            )
            .is_err()
        );
    }
}
