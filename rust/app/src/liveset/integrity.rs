//! Global ID & reference integrity checks, matching `liveset/integrity.py`.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::output;

use super::document::LiveSetDocument;
use super::findings::{Finding, listed_details};
use super::ids::{global_id_elements, pointee_references};

fn is_ascii_digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

fn id_sort_key(value: &str) -> (u8, i128, &str) {
    if is_ascii_digits(value)
        && let Ok(parsed) = value.parse::<i128>()
    {
        return (0, parsed, "");
    }
    (1, 0, value)
}

fn sorted_ids(values: HashSet<String>) -> Vec<Value> {
    let mut vec: Vec<String> = values.into_iter().collect();
    vec.sort_by(|a, b| id_sort_key(a).cmp(&id_sort_key(b)));
    vec.into_iter().map(Value::String).collect()
}

fn next_pointee_findings(document: &LiveSetDocument, numeric_ids: &[i128]) -> Vec<Finding> {
    let element = document.live_set().find("NextPointeeId");
    let raw = element.map(|el| el.get("Value").unwrap_or(""));
    let Some(raw_str) = raw.filter(|s| is_ascii_digits(s)) else {
        let mut details = Map::new();
        details.insert("value".into(), raw.map_or(Value::Null, |s| json!(s)));
        return vec![Finding {
            severity: "error",
            code: "next_pointee_id_missing",
            message: "LiveSet/NextPointeeId is missing or not an integer.",
            details,
        }];
    };
    let Ok(next_id) = raw_str.parse::<i128>() else {
        return Vec::new();
    };
    let max_id = numeric_ids.iter().copied().max().unwrap_or(-1);
    if max_id < next_id {
        return Vec::new();
    }
    vec![Finding {
        severity: "error",
        code: "next_pointee_id_too_low",
        message: "NextPointeeId is not above every global ID.",
        details: output::object(json!({
            "next_pointee_id": next_id,
            "max_id": max_id,
        })),
    }]
}

pub fn check_integrity(document: &LiveSetDocument) -> Vec<Finding> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for el in global_id_elements(&document.root) {
        let id = el.get("Id").unwrap_or("").to_string();
        *counts.entry(id).or_insert(0) += 1;
    }

    let invalid: HashSet<String> = counts
        .keys()
        .filter(|v| !is_ascii_digits(v))
        .cloned()
        .collect();
    let duplicate: HashSet<String> = counts
        .iter()
        .filter(|(_, seen)| **seen > 1)
        .map(|(k, _)| k.clone())
        .collect();
    let dangling: HashSet<String> = pointee_references(&document.root)
        .into_iter()
        .filter(|r| !counts.contains_key(*r))
        .map(str::to_string)
        .collect();

    let mut findings = Vec::new();
    for (code, message, offending) in [
        (
            "pointee_id_invalid",
            "Global IDs must be non-negative integers.",
            invalid,
        ),
        (
            "pointee_id_duplicate",
            "Global IDs must be unique across the set.",
            duplicate,
        ),
        (
            "pointee_ref_dangling",
            "PointeeId values must refer to an existing global ID.",
            dangling,
        ),
    ] {
        if !offending.is_empty() {
            findings.push(Finding {
                severity: "error",
                code,
                message,
                details: listed_details("ids", sorted_ids(offending)),
            });
        }
    }

    let numeric_ids: Vec<i128> = counts
        .keys()
        .filter(|v| is_ascii_digits(v))
        .filter_map(|v| v.parse::<i128>().ok())
        .collect();
    findings.extend(next_pointee_findings(document, &numeric_ids));
    findings
}

pub fn integrity_failed(path: &str, error_count: usize, findings: Vec<Value>) -> Stop {
    let details = output::object(json!({
        "path": path,
        "findings": findings,
    }));
    AppError::with_code(
        "SET_INTEGRITY_FAILED",
        format!("Live Set has {error_count} integrity error(s)"),
        Some("Open and re-save the set in Live, or restore it from a backup.".to_string()),
        ExitCode::ExecutionFailed,
        Some(details),
    )
    .into()
}
