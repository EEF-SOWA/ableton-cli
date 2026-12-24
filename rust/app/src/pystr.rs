//! Python string behavior that the original's output depends on.

/// `str.isspace` for one char: Unicode White_Space plus the ASCII separators U+001C..U+001F.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `str.strip()`.
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// What `int(text)` does with a string.
#[derive(Debug, PartialEq)]
pub enum IntParse {
    Value(i64),
    /// Python raises `ValueError`.
    Invalid,
    /// A well-formed ASCII integer beyond i64.
    Unsupported,
}

pub fn parse_int(text: &str) -> IntParse {
    // shortcut: Python also reads other Unicode decimal digits; add a digit table if one is needed.
    let trimmed = strip(text);
    let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let well_formed = !digits.is_empty()
        && !digits.starts_with('_')
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.chars().all(|c| c.is_ascii_digit() || c == '_');
    if !well_formed {
        return IntParse::Invalid;
    }
    let without_underscores = trimmed.replace('_', "");
    match without_underscores.parse::<i64>() {
        Ok(value) => IntParse::Value(value),
        Err(_) => IntParse::Unsupported,
    }
}

/// `str.casefold()`: lowercase plus the full-folding expansions `char::to_lowercase` lacks.
pub fn casefold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            'ß' | 'ẞ' => folded.push_str("ss"),
            'ſ' => folded.push('s'),
            'ŉ' => folded.push_str("\u{2bc}n"),
            'ǰ' => folded.push_str("j\u{30c}"),
            'ẖ' => folded.push_str("h\u{331}"),
            'ẗ' => folded.push_str("t\u{308}"),
            'ẘ' => folded.push_str("w\u{30a}"),
            'ẙ' => folded.push_str("y\u{30a}"),
            'ẚ' => folded.push_str("a\u{2be}"),
            'ﬀ' => folded.push_str("ff"),
            'ﬁ' => folded.push_str("fi"),
            'ﬂ' => folded.push_str("fl"),
            'ﬃ' => folded.push_str("ffi"),
            'ﬄ' => folded.push_str("ffl"),
            'ﬅ' | 'ﬆ' => folded.push_str("st"),
            _ => folded.extend(c.to_lowercase()),
        }
    }
    folded
}

/// `str(pathlib.Path(text))` on POSIX: drops empty and `.` components and trailing slashes.
pub fn path_str(text: &str) -> String {
    let leading_slashes = text.bytes().take_while(|&b| b == b'/').count();
    let prefix = match leading_slashes {
        0 => "",
        2 => "//",
        _ => "/",
    };
    let parts: Vec<&str> = text
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    match (prefix, parts.is_empty()) {
        ("", true) => ".".to_string(),
        (_, true) => prefix.to_string(),
        _ => format!("{prefix}{}", parts.join("/")),
    }
}

/// `repr(text)` matching Python's quoting and escaping for printable Unicode and ASCII controls.
pub fn repr_str(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut repr = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => repr.push_str("\\\\"),
            '\n' => repr.push_str("\\n"),
            '\r' => repr.push_str("\\r"),
            '\t' => repr.push_str("\\t"),
            c if c == quote => {
                repr.push('\\');
                repr.push(c);
            }
            c if c.is_ascii_control() => repr.push_str(&format!("\\x{:02x}", c as u32)),
            c if c.is_control() => {
                let code = c as u32;
                if code <= 0xff {
                    repr.push_str(&format!("\\x{code:02x}"));
                } else if code <= 0xffff {
                    repr.push_str(&format!("\\u{code:04x}"));
                } else {
                    repr.push_str(&format!("\\U{code:08x}"));
                }
            }
            c => repr.push(c),
        }
    }
    repr.push(quote);
    repr
}

/// Formats an `f64` like Python's `str(float)` (e.g. `12.0` keeps `.0`).
pub fn format_py_float(value: f64) -> String {
    crate::pyjson::py_float_repr(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_int_follows_python() {
        assert_eq!(parse_int(" 42\n"), IntParse::Value(42));
        assert_eq!(parse_int("-0_7"), IntParse::Value(-7));
        assert_eq!(parse_int("+9000"), IntParse::Value(9000));
        for invalid in [
            "", "1__0", "_1", "1_", "0x10", "1.5", "- 1", "abc", "é", "1é", "1½", "\u{661}",
        ] {
            assert_eq!(parse_int(invalid), IntParse::Invalid, "{invalid:?}");
        }
        assert_eq!(parse_int("\u{a0}7"), IntParse::Value(7));
        assert_eq!(parse_int("99999999999999999999"), IntParse::Unsupported);
    }

    #[test]
    fn casefold_expands_like_python() {
        assert_eq!(casefold("Straße ﬃ Kelvin"), "strasse ffi kelvin");
        assert_eq!(casefold("İ"), "i\u{307}");
    }

    #[test]
    fn path_str_matches_pathlib() {
        for (input, expected) in [
            ("", "."),
            ("./a//b/", "a/b"),
            ("//a", "//a"),
            ("///a", "/a"),
            ("a/./b/../c", "a/b/../c"),
            ("/", "/"),
            (".//", "."),
        ] {
            assert_eq!(path_str(input), expected, "{input:?}");
        }
    }

    #[test]
    fn repr_str_quotes_like_python() {
        assert_eq!(repr_str("abc"), "'abc'");
        assert_eq!(repr_str("it's"), "\"it's\"");
        assert_eq!(repr_str("a'b\"c"), "'a\\'b\"c'");
        assert_eq!(repr_str("a\\b\n\x01"), "'a\\\\b\\n\\x01'");
        assert_eq!(repr_str("é"), "'é'");
    }
}
