//! Output modes and the JSON envelope, as in `src/ableton_cli/output.py`.

use serde::Serialize;
use serde_json::ser::{Formatter, PrettyFormatter};
use serde_json::{Map, Serializer, Value, json};

use crate::errors::AppError;

#[derive(Clone, Copy, PartialEq)]
pub enum OutputMode {
    Human,
    Json,
}

pub fn success_payload(command: &str, args: Value, result: Value) -> Value {
    json!({
        "ok": true,
        "command": command,
        "args": args,
        "result": result,
        "error": null,
    })
}

pub fn error_payload(command: &str, args: Value, error: &AppError) -> Value {
    json!({
        "ok": false,
        "command": command,
        "args": args,
        "result": null,
        "error": {
            "code": error.code,
            "message": error.message,
            "hint": error.hint,
            "details": error.details,
        },
    })
}

/// Python's default `json.dumps` separators (`", "` and `": "`).
struct SpacedFormatter;

impl Formatter for SpacedFormatter {
    fn begin_array_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_key<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        writer.write_all(b": ")
    }
}

fn serialize_with(value: &Value, formatter: impl Formatter) -> String {
    let mut buffer = Vec::new();
    let mut serializer = Serializer::with_formatter(&mut buffer, formatter);
    // INFALLIBLE: a `Value` always serializes, and a `Vec` never fails to write.
    value.serialize(&mut serializer).unwrap();
    // INFALLIBLE: serde_json writes UTF-8.
    String::from_utf8(buffer).unwrap()
}

/// `json.dumps(value, ensure_ascii=False)`.
pub fn dumps(value: &Value) -> String {
    serialize_with(value, SpacedFormatter)
}

/// `json.dumps(value, ensure_ascii=False, indent=2)`.
pub(crate) fn dumps_indented(value: &Value) -> String {
    serialize_with(value, PrettyFormatter::with_indent(b"  "))
}

/// The map inside a `json!({...})` object literal.
pub fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => unreachable!("expected a JSON object, got {other}"),
    }
}

pub fn emit_json(payload: &Value) {
    println!("{}", dumps(payload));
}

/// `format_human_result` for a result that is a JSON object.
pub fn emit_human_result(command: &str, result: &Map<String, Value>, quiet: bool) {
    if quiet {
        return;
    }
    println!(
        "OK: {command}\n{}",
        dumps_indented(&Value::Object(result.clone()))
    );
}

pub fn emit_human_error(error: &AppError) {
    eprintln!("ERROR [{}] {}", error.code, error.message);
    if let Some(hint) = error.hint.as_deref().filter(|hint| !hint.is_empty()) {
        eprintln!("Hint: {hint}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumps_matches_python_separators_and_keeps_unicode() {
        let value = json!({"b": [1, 2, {}], "a": null, "text": "h\u{e9}llo\n\u{1}"});
        assert_eq!(
            dumps(&value),
            "{\"b\": [1, 2, {}], \"a\": null, \"text\": \"h\u{e9}llo\\n\\u0001\"}"
        );
    }

    #[test]
    fn dumps_indented_matches_python_indent() {
        let value = json!({"a": [], "b": {"c": 1}});
        assert_eq!(
            dumps_indented(&value),
            "{\n  \"a\": [],\n  \"b\": {\n    \"c\": 1\n  }\n}"
        );
    }
}
