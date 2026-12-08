//! Offline `set lint`, matching `liveset/lint.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;

use super::document::LiveSetDocument;
use super::integrity::{check_integrity, integrity_failed};
use super::media::scan_media;

pub fn lint_live_set(document: &LiveSetDocument) -> Map<String, Value> {
    let media = scan_media(document);
    let mut findings = check_integrity(document);
    findings.extend(media.findings);

    let error_count = findings.iter().filter(|f| f.severity == "error").count();
    let warning_count = findings.iter().filter(|f| f.severity == "warning").count();
    let finding_payloads: Vec<Value> = findings.into_iter().map(|f| f.to_payload()).collect();

    output::object(json!({
        "path": document.path_str,
        "version": document.version.to_payload(),
        "error_count": error_count,
        "warning_count": warning_count,
        "findings": finding_payloads,
        "media": media.summary,
    }))
}

pub fn require_no_errors(report: Map<String, Value>) -> Result<Map<String, Value>, Stop> {
    let error_count = report
        .get("error_count")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if error_count == 0 {
        return Ok(report);
    }
    let path = report
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Err(integrity_failed(&path, error_count, findings))
}
