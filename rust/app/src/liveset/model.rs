//! Strict element access over a loaded Live Set, matching `liveset/model.py`.

use std::collections::HashMap;

use serde_json::json;

use crate::errors::{AppError, ExitCode, Stop};
use crate::output;
use crate::pystr;

use super::document::LiveSetDocument;
use super::xml::XmlNode;

pub fn schema_unsupported_path(path_str: &str, element: &str, message: &str) -> Stop {
    let file_name = std::path::Path::new(path_str)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path_str);
    let details = output::object(json!({
        "path": path_str,
        "element": element,
    }));
    AppError::with_code(
        "SET_SCHEMA_UNSUPPORTED",
        format!("{file_name}: {message}"),
        Some(
            "Re-save the set in a supported Live version, or report the set structure.".to_string(),
        ),
        ExitCode::InvalidArgument,
        Some(details),
    )
    .into()
}

pub fn schema_unsupported(document: &LiveSetDocument, element: &str, message: &str) -> Stop {
    schema_unsupported_path(&document.path_str, element, message)
}

pub fn require<'a>(
    document: &LiveSetDocument,
    parent: &'a XmlNode,
    path: &str,
    where_ctx: &str,
) -> Result<&'a XmlNode, Stop> {
    parent.find(path).ok_or_else(|| {
        let location = if where_ctx.is_empty() {
            path.to_string()
        } else {
            format!("{where_ctx}/{path}")
        };
        schema_unsupported(document, &location, &format!("missing element {location}"))
    })
}

pub fn require_mut_by_path<'a>(
    doc_path_str: &str,
    parent: &'a mut XmlNode,
    path: &str,
    where_ctx: &str,
) -> Result<&'a mut XmlNode, Stop> {
    if parent.find(path).is_none() {
        let location = if where_ctx.is_empty() {
            path.to_string()
        } else {
            format!("{where_ctx}/{path}")
        };
        return Err(schema_unsupported_path(
            doc_path_str,
            &location,
            &format!("missing element {location}"),
        ));
    }
    // INFALLIBLE: `find` just succeeded above.
    Ok(parent.find_mut(path).unwrap())
}

pub fn require_value<'a>(
    document: &LiveSetDocument,
    parent: &'a XmlNode,
    path: &str,
    where_ctx: &str,
) -> Result<&'a str, Stop> {
    let element = require(document, parent, path, where_ctx)?;
    element.get("Value").ok_or_else(|| {
        let location = if where_ctx.is_empty() {
            path.to_string()
        } else {
            format!("{where_ctx}/{path}")
        };
        schema_unsupported(
            document,
            &location,
            &format!("element {location} has no Value"),
        )
    })
}

pub fn track_name(document: &LiveSetDocument, track: &XmlNode) -> Result<String, Stop> {
    let user = require_value(document, track, "Name/UserName", &track.tag)?;
    if !user.is_empty() {
        return Ok(user.to_string());
    }
    let effective = require_value(document, track, "Name/EffectiveName", &track.tag)?;
    Ok(effective.to_string())
}

pub fn parse_int(document: &LiveSetDocument, raw: &str, element: &str) -> Result<i64, Stop> {
    match pystr::parse_int(raw) {
        pystr::IntParse::Value(v) => Ok(v),
        pystr::IntParse::Invalid => {
            let shown = pystr::repr_ascii(raw).ok_or(Stop::Fallback)?;
            Err(schema_unsupported(
                document,
                element,
                &format!("{element} is not a number: {shown}"),
            ))
        }
        pystr::IntParse::Unsupported => Err(Stop::Fallback),
    }
}

pub fn parse_float(document: &LiveSetDocument, raw: &str, element: &str) -> Result<f64, Stop> {
    let trimmed = pystr::strip(raw);
    if let Ok(v) = trimmed.parse::<f64>()
        && v.is_finite()
    {
        return Ok(v);
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "nan" | "+nan" | "-nan" | "inf" | "+inf" | "-inf" | "infinity" | "+infinity" | "-infinity"
    ) {
        return Err(Stop::Fallback);
    }
    let shown = pystr::repr_ascii(raw).ok_or(Stop::Fallback)?;
    Err(schema_unsupported(
        document,
        element,
        &format!("{element} is not a number: {shown}"),
    ))
}

pub fn envelope_events_by_target(root: &XmlNode) -> HashMap<String, Vec<&XmlNode>> {
    let mut envelopes = HashMap::new();
    for envelope in root.iter_tag("AutomationEnvelope") {
        let Some(target) = envelope.find("EnvelopeTarget/PointeeId") else {
            continue;
        };
        let Some(events) = envelope.find("Automation/Events") else {
            continue;
        };
        let key = target.get("Value").unwrap_or("").to_string();
        let list: Vec<&XmlNode> = events.children.iter().collect();
        envelopes.insert(key, list);
    }
    envelopes
}

/// Formats a float matching Python's `str(int(n)) if n.is_integer() else repr(n)` for XML attributes.
pub fn format_xml_number(value: f64) -> Result<String, Stop> {
    if !value.is_finite() {
        return Err(Stop::Fallback);
    }
    if value == 0.0 {
        return Ok("0".to_string());
    }
    if value.fract() == 0.0 {
        return Ok(py_int_str(value));
    }
    Ok(py_float_repr(value))
}

/// `str(int(value))` for an integral finite float, exact past i64 like Python's unbounded int.
fn py_int_str(value: f64) -> String {
    if value.abs() < 9e18 {
        return format!("{}", value as i64);
    }
    // value = mantissa * 2^shift exactly; double base-1e9 limbs to print every digit.
    let bits = value.abs().to_bits();
    let shift = ((bits >> 52) & 0x7ff) - 1075;
    let mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
    let mut limbs = vec![mantissa % 1_000_000_000, mantissa / 1_000_000_000];
    for _ in 0..shift {
        let mut carry = 0;
        for limb in &mut limbs {
            let doubled = *limb * 2 + carry;
            *limb = doubled % 1_000_000_000;
            carry = doubled / 1_000_000_000;
        }
        if carry > 0 {
            limbs.push(carry);
        }
    }
    let mut digits = if value < 0.0 { "-" } else { "" }.to_string();
    let mut rev = limbs.iter().rev().skip_while(|limb| **limb == 0);
    if let Some(top) = rev.next() {
        digits.push_str(&top.to_string());
    }
    for limb in rev {
        digits.push_str(&format!("{limb:09}"));
    }
    digits
}

/// Python's `repr(float)`: shortest round-trip digits, exponent form below 1e-4 or from 1e16.
pub fn py_float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    let abs = value.abs();
    if abs != 0.0 && !(1e-4..1e16).contains(&abs) {
        let text = format!("{value:e}");
        let (mantissa, exp) = text.split_once('e').unwrap_or((&text, "0"));
        let exp: i32 = exp.parse().unwrap_or(0);
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", exp.abs());
    }
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

/// Formats a float using Python's `f"{value:g}"` semantics (6 significant digits).
pub fn format_py_g(value: f64) -> Result<String, Stop> {
    if !value.is_finite() {
        return Err(Stop::Fallback);
    }
    if value == 0.0 {
        return Ok(if value.is_sign_negative() { "-0" } else { "0" }.to_string());
    }
    let sign = if value < 0.0 { "-" } else { "" };
    let abs = value.abs();
    let exp = abs.log10().floor() as i32;
    // Python :g uses precision=6; switches to scientific if exp < -4 or exp >= 6.
    if (-4..6).contains(&exp) {
        let decimals = (5 - exp).max(0) as usize;
        let formatted = format!("{abs:.decimals$}");
        let trimmed = if formatted.contains('.') {
            formatted
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        } else {
            formatted
        };
        Ok(format!("{sign}{trimmed}"))
    } else {
        let raw = format!("{abs:.5e}");
        let (mantissa, exp_part) = raw.split_once('e').unwrap();
        let mantissa_trimmed = if mantissa.contains('.') {
            mantissa.trim_end_matches('0').trim_end_matches('.')
        } else {
            mantissa
        };
        let exp_num: i32 = exp_part.parse().unwrap_or(0);
        Ok(format!("{sign}{mantissa_trimmed}e{exp_num:+03}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_formatting_matches_python_xml_and_g() {
        assert_eq!(format_xml_number(120.0).ok().as_deref(), Some("120"));
        assert_eq!(format_xml_number(0.5).ok().as_deref(), Some("0.5"));
        assert_eq!(format_xml_number(-0.0).ok().as_deref(), Some("0"));
        assert!(format_xml_number(f64::NAN).is_err());
        assert!(format_xml_number(f64::INFINITY).is_err());
        assert_eq!(
            format_xml_number(1.2246467991473532e-16).ok().as_deref(),
            Some("1.2246467991473532e-16")
        );
        assert_eq!(format_xml_number(-1e-5).ok().as_deref(), Some("-1e-05"));
        assert_eq!(
            format_xml_number(1e16).ok().as_deref(),
            Some("10000000000000000")
        );
        assert_eq!(
            format_xml_number(1e23).ok().as_deref(),
            Some("99999999999999991611392")
        );
        assert_eq!(
            format_xml_number(-1e40).ok().as_deref(),
            Some("-10000000000000000303786028427003666890752")
        );
        assert_eq!(py_float_repr(1e16), "1e+16");
        assert_eq!(py_float_repr(9000.0), "9000.0");
        assert_eq!(py_float_repr(-0.0), "-0.0");

        assert_eq!(format_py_g(20.0).ok().as_deref(), Some("20"));
        assert_eq!(format_py_g(128.5).ok().as_deref(), Some("128.5"));
        assert_eq!(format_py_g(120.1234567).ok().as_deref(), Some("120.123"));
        assert_eq!(format_py_g(1_000_000.0).ok().as_deref(), Some("1e+06"));
    }
}

/// Python's `f"{value:.{precision}g}"` for a finite float.
pub fn format_py_g_precision(value: f64, precision: usize) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    let sci = format!("{:.*e}", precision - 1, value);
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let trim = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if (-4..precision as i32).contains(&exp) {
        let decimals = (precision as i32 - 1 - exp) as usize;
        trim(&format!("{value:.decimals$}"))
    } else {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{}e{sign}{:02}", trim(mantissa), exp.abs())
    }
}

#[cfg(test)]
mod format_g_tests {
    use super::format_py_g_precision;

    #[test]
    fn matches_python_g10() {
        for (value, expected) in [
            (0.5, "0.5"),
            (0.699999988079071, "0.6999999881"),
            (1.0, "1"),
            (1e-5, "1e-05"),
            (12345678901.0, "1.23456789e+10"),
            (-0.25, "-0.25"),
            (0.0, "0"),
        ] {
            assert_eq!(format_py_g_precision(value, 10), expected);
        }
    }
}
