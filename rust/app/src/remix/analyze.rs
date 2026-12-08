//! Audio section/beatgrid import and manual analysis metadata, as in `src/ableton_cli/remix/analyze.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;
use crate::pystr::{self, IntParse};

use super::manifest::{load_manifest, remix_error, resolve_manifest_path, save_manifest};

fn parse_section(raw: &str) -> Result<Value, Stop> {
    let (name_part, range_part) = match raw.split_once(':') {
        Some((n, r)) => (n, r),
        None => (raw, ""),
    };
    let name = pystr::strip(name_part);
    if name.is_empty() || !range_part.contains('-') {
        return Err(remix_error(
            format!("invalid section spec: {}", pystr::repr_str(raw)),
            "Use section specs like intro:1-8,verse:9-24.",
        )
        .into());
    }
    let (start_raw, end_raw) = range_part.split_once('-').unwrap();
    let start_bar = match pystr::parse_int(pystr::strip(start_raw)) {
        IntParse::Value(v) => v,
        IntParse::Invalid => {
            return Err(remix_error(
                format!("section bars must be integers: {}", pystr::repr_str(raw)),
                "Use section specs like chorus:33-48.",
            )
            .into());
        }
        IntParse::Unsupported => return Err(Stop::Fallback),
    };
    let end_bar = match pystr::parse_int(pystr::strip(end_raw)) {
        IntParse::Value(v) => v,
        IntParse::Invalid => {
            return Err(remix_error(
                format!("section bars must be integers: {}", pystr::repr_str(raw)),
                "Use section specs like chorus:33-48.",
            )
            .into());
        }
        IntParse::Unsupported => return Err(Stop::Fallback),
    };
    if start_bar < 1 || end_bar < start_bar {
        return Err(remix_error(
            format!(
                "section range must be 1-based and increasing: {}",
                pystr::repr_str(raw)
            ),
            "Use start_bar >= 1 and end_bar >= start_bar.",
        )
        .into());
    }
    Ok(json!({
        "name": name,
        "start_bar": start_bar,
        "end_bar": end_bar,
    }))
}

pub fn parse_sections(sections: &str) -> Result<Vec<Value>, Stop> {
    let mut parsed = Vec::new();
    for item in sections.split(',') {
        if !pystr::strip(item).is_empty() {
            parsed.push(parse_section(item)?);
        }
    }
    if parsed.is_empty() {
        return Err(remix_error(
            "sections must not be empty",
            "Use section specs like intro:1-8,chorus:33-48.",
        )
        .into());
    }
    Ok(parsed)
}

pub fn import_sections(project: &str, sections: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let parsed = parse_sections(sections)?;
    manifest.insert("sections".to_string(), Value::Array(parsed.clone()));
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "sections": parsed,
        "section_count": parsed.len(),
    })))
}

pub fn import_beatgrid(project: &str, downbeats: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let mut parsed = Vec::new();
    for item in downbeats.split(',') {
        let trimmed = pystr::strip(item);
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = trimmed.parse::<f64>() else {
            return Err(remix_error(
                "downbeats must be comma-separated numbers",
                "Use --downbeats '0.0,1.395,2.790'.",
            )
            .into());
        };
        if !val.is_finite() {
            return Err(Stop::Fallback);
        }
        parsed.push(val);
    }
    manifest.insert("downbeats".to_string(), json!(parsed));
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "downbeats": parsed,
        "downbeat_count": parsed.len(),
    })))
}

pub fn analyze_audio(
    project: &str,
    detect: &str,
    manual_bpm: Option<f64>,
    manual_key: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let requested: Vec<String> = detect
        .split(',')
        .map(pystr::strip)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut confidence = Map::new();
    if let Some(bpm) = manual_bpm {
        if !bpm.is_finite() {
            return Err(Stop::Fallback);
        }
        manifest.insert("detected_bpm".to_string(), json!(bpm));
        confidence.insert("bpm".to_string(), json!(1.0));
    }
    if let Some(key) = manual_key {
        manifest.insert("detected_key".to_string(), json!(pystr::strip(key)));
        confidence.insert("key".to_string(), json!(1.0));
    }
    for item in &requested {
        confidence.entry(item.clone()).or_insert_with(|| json!(0.0));
    }
    manifest.insert(
        "analysis_confidence".to_string(),
        Value::Object(confidence.clone()),
    );
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "detect": requested,
        "bpm": manifest.get("detected_bpm").cloned().unwrap_or(Value::Null),
        "key": manifest.get("detected_key").cloned().unwrap_or(Value::Null),
        "sections": manifest.get("sections").cloned().unwrap_or_else(|| json!([])),
        "confidence": Value::Object(confidence),
        "provider": "manual",
    })))
}
