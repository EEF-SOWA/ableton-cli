//! Python `json.dumps` text: default separators and `float.__repr__` numbers.

use std::io::{self, Write};

use serde::Serialize;
use serde_json::ser::{Formatter, PrettyFormatter};
use serde_json::{Serializer, Value};

/// Python `repr(float)`: shortest round-trip digits, exponent form outside `1e-4 <= |x| < 1e16`.
pub fn py_float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    let scientific = format!("{value:e}");
    // INFALLIBLE: Rust's `{:e}` of a finite value always writes `<mantissa>e<exponent>`.
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    if (-4..16).contains(&exponent) {
        let fixed = format!("{value}");
        if fixed.contains('.') {
            fixed
        } else {
            format!("{fixed}.0")
        }
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exponent.abs())
    }
}

fn write_ascii_escaped<W: ?Sized + Write>(writer: &mut W, fragment: &str) -> io::Result<()> {
    for ch in fragment.chars() {
        // Python's ensure_ascii also escapes DEL.
        if ch.is_ascii() && ch != '\x7f' {
            writer.write_all(&[ch as u8])?;
        } else {
            let mut units = [0u16; 2];
            for unit in ch.encode_utf16(&mut units) {
                write!(writer, "\\u{unit:04x}")?;
            }
        }
    }
    Ok(())
}

/// Python's default `json.dumps` separators (`", "` and `": "`).
struct Spaced {
    ensure_ascii: bool,
}

impl Formatter for Spaced {
    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_key<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b": ")
    }

    fn write_f64<W: ?Sized + Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(py_float_repr(value).as_bytes())
    }

    fn write_string_fragment<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        if self.ensure_ascii {
            write_ascii_escaped(writer, fragment)
        } else {
            writer.write_all(fragment.as_bytes())
        }
    }
}

/// `indent=2` layout with Python float text.
struct Indented(PrettyFormatter<'static>);

impl Formatter for Indented {
    fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_array(writer)
    }

    fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_object(writer)
    }

    fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_object_key(writer, first)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_object_value(writer)
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_object_value(writer)
    }

    fn write_f64<W: ?Sized + Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(py_float_repr(value).as_bytes())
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
    serialize_with(
        value,
        Spaced {
            ensure_ascii: false,
        },
    )
}

/// `json.dumps(value)` with the default `ensure_ascii=True`.
#[allow(dead_code)]
pub fn dumps_ascii(value: &Value) -> String {
    serialize_with(value, Spaced { ensure_ascii: true })
}

/// `json.dumps(value, ensure_ascii=False, indent=2)`.
pub fn dumps_indented(value: &Value) -> String {
    serialize_with(value, Indented(PrettyFormatter::with_indent(b"  ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_match_python_repr() {
        let cases = [
            (1.0, "1.0"),
            (0.0001, "0.0001"),
            (1e-5, "1e-05"),
            (5e-5, "5e-05"),
            (1.5e-7, "1.5e-07"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (-0.0, "-0.0"),
            (123456789.123, "123456789.123"),
            (f64::NAN, "nan"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
        ];
        for (value, expected) in cases {
            assert_eq!(py_float_repr(value), expected, "{value}");
        }
        assert_eq!(
            dumps(&json!({"a": 1e-5, "b": [2.5, 3]})),
            r#"{"a": 1e-05, "b": [2.5, 3]}"#
        );
        assert_eq!(dumps_indented(&json!({"a": 1e-5})), "{\n  \"a\": 1e-05\n}");
    }

    #[test]
    fn ensure_ascii_escapes_like_python() {
        let value = json!({"name": "한글 🎹", "q": "a\"b"});
        assert_eq!(
            dumps_ascii(&value),
            r#"{"name": "\ud55c\uae00 \ud83c\udfb9", "q": "a\"b"}"#
        );
        assert_eq!(dumps(&value), r#"{"name": "한글 🎹", "q": "a\"b"}"#);
    }
}
