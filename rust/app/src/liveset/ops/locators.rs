//! Replace arrangement locators (`liveset/ops/locators.py`).

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

use super::super::document::LiveSetDocument;
use super::super::model::format_xml_number;
use super::super::xml::XmlNode;

fn invalid(message: impl Into<String>, hint: &str) -> Stop {
    AppError::invalid_argument(message, hint).into()
}

pub fn parse_locators_json(locators_json: &str) -> Result<Vec<(f64, String)>, Stop> {
    // NaN/Infinity, which Python accepts, still fall back.
    let parsed: Value =
        serde_json::from_str(locators_json).map_err(
            |err| match crate::notes::py_json_decode_msg(locators_json, &err) {
                Some(msg) => invalid(
                    format!("locators_json must be valid JSON: {msg}"),
                    "Pass a JSON array.",
                ),
                None => Stop::Fallback,
            },
        )?;
    let Some(items) = parsed.as_array() else {
        return Err(invalid(
            "locators_json must decode to an array",
            "Pass a JSON array.",
        ));
    };
    let mut validated = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(invalid(
                format!("locators[{idx}] must have exactly 'time' and 'name'"),
                "Pass JSON objects like {time: 0, name: Intro}.",
            ));
        };
        if obj.len() != 2 || !obj.contains_key("time") || !obj.contains_key("name") {
            return Err(invalid(
                format!("locators[{idx}] must have exactly 'time' and 'name'"),
                "Pass JSON objects like {time: 0, name: Intro}.",
            ));
        }
        let raw_time = &obj["time"];
        let Some(time) = raw_time
            .as_f64()
            .filter(|t| !raw_time.is_boolean() && t.is_finite() && *t >= 0.0)
        else {
            return Err(invalid(
                format!("locators[{idx}].time must be a finite number >= 0"),
                "Use non-negative beat times.",
            ));
        };
        let Some(raw_name) = obj["name"].as_str() else {
            return Err(invalid(
                format!("locators[{idx}].name must be a non-empty string"),
                "Pass a non-empty locator name.",
            ));
        };
        let trimmed = pystr::strip(raw_name);
        if trimmed.is_empty() {
            return Err(invalid(
                format!("locators[{idx}].name must be a non-empty string"),
                "Pass a non-empty locator name.",
            ));
        }
        validated.push((time, trimmed.to_string()));
    }
    validated.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(validated)
}

fn ensure_locator_container(live_set: &mut XmlNode) -> &mut XmlNode {
    if live_set.child("Locators").is_none() {
        live_set.sub_element("Locators");
    }
    let parent = live_set.child_mut("Locators").unwrap();
    if parent.child("Locators").is_none() {
        parent.sub_element("Locators");
    }
    parent.child_mut("Locators").unwrap()
}

pub fn replace_locators(
    document: &mut LiveSetDocument,
    validated: &[(f64, String)],
) -> Result<Map<String, Value>, Stop> {
    let container = ensure_locator_container(document.live_set_mut());
    let replaced_count = container.children.len();
    container.children.clear();

    let mut payload_locators = Vec::with_capacity(validated.len());
    for (idx, (time, name)) in validated.iter().enumerate() {
        let loc = container.sub_element("Locator");
        loc.set("Id", idx.to_string());
        let time_el = loc.sub_element("Time");
        time_el.set("Value", format_xml_number(*time)?);
        let name_el = loc.sub_element("Name");
        name_el.set("Value", name);
        payload_locators.push(json!({ "time": time, "name": name }));
    }

    Ok(output::object(json!({
        "locator_count": validated.len(),
        "replaced_count": replaced_count,
        "locators": payload_locators,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_json_is_invalid_argument_with_python_message() {
        for (raw, message) in [
            ("", "locators_json must be valid JSON: Expecting value"),
            (
                "[{\"time\":0,\"name\":\"a\"},]",
                "locators_json must be valid JSON: Illegal trailing comma before end of array",
            ),
            ("[] x", "locators_json must be valid JSON: Extra data"),
        ] {
            match parse_locators_json(raw) {
                Err(Stop::Error(error)) => {
                    assert_eq!(error.code, "INVALID_ARGUMENT");
                    assert_eq!(error.message, message);
                }
                _ => panic!("expected INVALID_ARGUMENT for {raw:?}"),
            }
        }
        assert!(matches!(parse_locators_json("[NaN]"), Err(Stop::Fallback)));
    }
}
