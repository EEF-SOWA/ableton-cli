//! Remix manifest QA checks, as in `src/ableton_cli/remix/qa.py`.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;

use super::manifest::{load_manifest, resolve_manifest_path};

pub fn run_qa(project: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let manifest = load_manifest(&manifest_path)?;
    let mut errors: Vec<Value> = Vec::new();
    let mut warnings: Vec<Value> = Vec::new();

    let source_path = manifest
        .get("source_audio_path")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !Path::new(source_path).exists() {
        errors.push(json!({
            "code": "missing_source_audio",
            "message": source_path,
        }));
    }

    if let Some(assets) = manifest.get("assets").and_then(Value::as_array) {
        for asset in assets {
            let asset_path = asset.get("path").and_then(Value::as_str).unwrap_or("");
            if !Path::new(asset_path).exists() {
                errors.push(json!({
                    "code": "missing_asset",
                    "message": asset_path,
                }));
            }
        }
    }

    let has_sections = manifest
        .get("sections")
        .and_then(Value::as_array)
        .is_some_and(|s| !s.is_empty());
    if !has_sections {
        warnings.push(json!({
            "code": "missing_sections",
            "message": "No section map has been imported.",
        }));
    }

    if manifest.get("arrangement_plan").is_none_or(Value::is_null) {
        warnings.push(json!({
            "code": "missing_arrangement_plan",
            "message": "No remix plan has been generated.",
        }));
    }

    let rights_unspecified = match manifest.get("rights_status") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty() || s == "unspecified",
        _ => false,
    };
    if rights_unspecified {
        warnings.push(json!({
            "code": "rights_status_unspecified",
            "message": "Set rights_status for cleared, private, or original material.",
        }));
    }

    Ok(output::object(json!({
        "project": manifest_path,
        "ok": errors.is_empty(),
        "error_count": errors.len(),
        "warning_count": warnings.len(),
        "errors": errors,
        "warnings": warnings,
    })))
}
