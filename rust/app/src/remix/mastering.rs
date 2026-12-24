//! Remix mastering targets, references, reports, chain plans, and QA, as in `src/ableton_cli/remix/mastering.py`.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;
use crate::pystr;

use super::manifest::{
    dumps_sorted_ascii, expanduser, load_manifest, posix_stem, remix_error, resolve_manifest_path,
    resolve_path_strict_false, save_manifest,
};
use super::mastering_profiles::{list_profiles, profile_targets};
use super::pyrand::round6;

fn report_fields(kind: &str) -> Option<(&'static [&'static str], &'static str)> {
    match kind {
        "loudness" => Some((
            &[
                "path",
                "integrated_lufs",
                "true_peak_dbtp",
                "crest_db",
                "clipping_sample_count",
            ],
            "path",
        )),
        "spectrum" => Some((&["path", "bands", "stereo", "warnings"], "path")),
        "reference_compare" => Some((&["candidate", "reference", "delta"], "candidate")),
        _ => None,
    }
}

fn now_iso_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn has_extreme_float(value: &Value) -> bool {
    match value {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && !(n.is_i64() || n.is_u64())
                && f != 0.0
            {
                let a = f.abs();
                return !(1e-4..1e16).contains(&a);
            }
            false
        }
        Value::Array(items) => items.iter().any(has_extreme_float),
        Value::Object(map) => map.values().any(has_extreme_float),
        _ => false,
    }
}

fn py_number_f64(val: &Value) -> Option<f64> {
    if val.is_boolean() {
        return None;
    }
    val.as_f64()
}

fn py_number_str(val: &Value) -> String {
    if let Some(i) = val.as_i64() {
        i.to_string()
    } else if let Some(u) = val.as_u64() {
        u.to_string()
    } else if let Some(f) = val.as_f64() {
        pystr::format_py_float(f)
    } else {
        val.to_string()
    }
}

pub fn profiles_list() -> Map<String, Value> {
    list_profiles()
}

#[allow(clippy::too_many_arguments)]
pub fn set_targets(
    project: &str,
    profile: &str,
    integrated_lufs: Option<f64>,
    true_peak_dbtp_max: Option<f64>,
    lra_lu_min: Option<f64>,
    lra_lu_max: Option<f64>,
    crest_db_min: Option<f64>,
    spectrum_profile: Option<&str>,
    notes: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let mut targets = profile_targets(profile)?;
    if let Some(v) = integrated_lufs {
        targets.insert("integrated_lufs".to_string(), json!(v));
    }
    if let Some(v) = true_peak_dbtp_max {
        targets.insert("true_peak_dbtp_max".to_string(), json!(v));
    }
    if let Some(v) = lra_lu_min {
        targets.insert("lra_lu_min".to_string(), json!(v));
    }
    if let Some(v) = lra_lu_max {
        targets.insert("lra_lu_max".to_string(), json!(v));
    }
    if let Some(v) = crest_db_min {
        targets.insert("crest_db_min".to_string(), json!(v));
    }
    if let Some(v) = spectrum_profile {
        targets.insert("spectrum_profile".to_string(), json!(v));
    }
    if let Some(v) = notes {
        targets.insert("notes".to_string(), json!(v));
    }
    manifest.insert(
        "mastering_targets".to_string(),
        Value::Object(targets.clone()),
    );
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "mastering_targets": Value::Object(targets),
    })))
}

pub fn add_reference(
    project: &str,
    path: &str,
    role: &str,
    reference_id: &str,
    notes: &str,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let audio_path = expanduser(path)?;
    if !Path::new(&audio_path).exists() {
        return Err(remix_error(
            format!("reference track not found: {audio_path}"),
            "Pass an existing --path for the reference track.",
        )
        .into());
    }
    let mut refs = manifest
        .get("reference_tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if refs
        .iter()
        .any(|item| item.get("id").and_then(Value::as_str) == Some(reference_id))
    {
        return Err(remix_error(
            format!("reference id already exists: {reference_id}"),
            "Use a unique --id or remove the existing reference.",
        )
        .into());
    }
    let resolved_path = resolve_path_strict_false(&audio_path)?;
    let reference = output::object(json!({
        "id": reference_id,
        "path": resolved_path,
        "role": role,
        "notes": notes,
    }));
    refs.push(Value::Object(reference.clone()));
    manifest.insert("reference_tracks".to_string(), Value::Array(refs));
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "reference": Value::Object(reference),
    })))
}

pub fn list_references(project: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let manifest = load_manifest(&manifest_path)?;
    let references = manifest
        .get("reference_tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(output::object(json!({
        "project": manifest_path,
        "reference_count": references.len(),
        "references": references,
    })))
}

pub fn remove_reference(project: &str, reference_id: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let references = manifest
        .get("reference_tracks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let kept: Vec<Value> = references
        .iter()
        .filter(|item| item.get("id").and_then(Value::as_str) != Some(reference_id))
        .cloned()
        .collect();
    if kept.len() == references.len() {
        return Err(remix_error(
            format!("reference id not found: {reference_id}"),
            "Use 'remix mastering reference list' to inspect references.",
        )
        .into());
    }
    let count = kept.len();
    manifest.insert("reference_tracks".to_string(), Value::Array(kept));
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "removed": reference_id,
        "reference_count": count,
    })))
}

fn read_report(report_path: &str) -> Result<Map<String, Value>, Stop> {
    let path = Path::new(report_path);
    if !path.is_file() {
        return Err(remix_error(
            format!("report not found: {report_path}"),
            "Pass the --report-out path of an analysis command.",
        )
        .into());
    }
    let raw = fs::read_to_string(path).map_err(|_| Stop::Fallback)?;
    // Python formats `({exc.msg})` on malformed JSON; fall back so exact syntax message matches.
    let value: Value = serde_json::from_str(&raw).map_err(|_| Stop::Fallback)?;
    let Some(obj) = value.as_object() else {
        return Err(remix_error(
            format!("report must be a JSON object: {report_path}"),
            "Pass the --report-out path of an analysis command.",
        )
        .into());
    };
    Ok(obj.clone())
}

pub fn add_report(project: &str, kind: &str, report: &str) -> Result<Map<String, Value>, Stop> {
    let Some((fields, source_field)) = report_fields(kind) else {
        return Err(remix_error(
            format!("unsupported report kind: {kind}"),
            "Use one of: loudness, spectrum, reference_compare.",
        )
        .into());
    };
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let report_path = resolve_path_strict_false(&expanduser(report)?)?;
    let payload = read_report(&report_path)?;
    let missing: Vec<&str> = fields
        .iter()
        .copied()
        .filter(|field| !payload.contains_key(*field))
        .collect();
    if !missing.is_empty() {
        return Err(remix_error(
            format!(
                "{kind} report {report_path} is missing {}",
                missing.join(", ")
            ),
            format!("Pass a report written by 'ableton-cli analysis ... --report-out' for {kind}."),
        )
        .into());
    }
    let payload_val = Value::Object(payload.clone());
    if has_extreme_float(&payload_val) {
        return Err(Stop::Fallback);
    }
    let source_raw = payload
        .get(source_field)
        .and_then(Value::as_str)
        .ok_or(Stop::Fallback)?;
    let source_audio_path = resolve_path_strict_false(&expanduser(source_raw)?)?;
    let stem = posix_stem(&source_audio_path);
    let dump_len = dumps_sorted_ascii(&payload_val).len();
    let record = output::object(json!({
        "id": format!("{stem}-{kind}-{dump_len}"),
        "kind": kind,
        "path": report_path,
        "source_audio_path": source_audio_path,
        "created_at": now_iso_utc(),
    }));
    let mut reports = manifest
        .get("analysis_reports")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    reports.push(Value::Object(record.clone()));
    manifest.insert("analysis_reports".to_string(), Value::Array(reports));
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "report": Value::Object(record),
    })))
}

fn limiter_ceiling_native_value(value: Option<&Value>) -> f64 {
    let Some(val) = value.and_then(py_number_f64) else {
        return 0.9701444506645203;
    };
    round6(((val + 35.0) / 35.0).clamp(0.0, 1.0))
}

fn device_display_name(device_type: &str) -> Option<&'static str> {
    match device_type {
        "utility" => Some("Utility"),
        "eq8" => Some("EQ Eight"),
        "compressor" => Some("Compressor"),
        "limiter" => Some("Limiter"),
        _ => None,
    }
}

fn planned_device(name: &str, targets: &Map<String, Value>) -> Result<Value, Stop> {
    match name.to_lowercase().as_str() {
        "utility" => Ok(json!({
            "type": "utility",
            "purpose": "input_gain_and_width",
            "parameters": {"gain": 0.0, "width": 1.0},
        })),
        "eq8" => Ok(json!({
            "type": "eq8",
            "purpose": "broad_tonal_balance",
            "parameters": [],
        })),
        "compressor" => Ok(json!({
            "type": "compressor",
            "purpose": "gentle_bus_control",
            "parameters": {},
        })),
        "limiter" => {
            let ceiling = limiter_ceiling_native_value(targets.get("true_peak_dbtp_max"));
            Ok(json!({
                "type": "limiter",
                "purpose": "ceiling",
                "parameters": {"ceiling": ceiling},
            }))
        }
        _ => Err(remix_error(
            format!("unsupported mastering chain device: {name}"),
            "Use utility, eq8, compressor, and/or limiter.",
        )
        .into()),
    }
}

fn plan_steps(plan: &Map<String, Value>) -> Result<Vec<Value>, Stop> {
    let mut steps = Vec::new();
    let Some(devices) = plan.get("devices").and_then(Value::as_array) else {
        return Ok(steps);
    };
    for device in devices {
        let device_type = device
            .get("type")
            .and_then(Value::as_str)
            .ok_or(Stop::Fallback)?;
        let display_name = device_display_name(device_type).ok_or(Stop::Fallback)?;
        steps.push(json!({
            "name": "device_insert",
            "args": {
                "track_ref": {"mode": "main"},
                "device_name": display_name,
                "index": -1,
            },
        }));
        if let Some(params) = device.get("parameters").and_then(Value::as_object) {
            for (key, value) in params {
                if let Some(num) = py_number_f64(value) {
                    steps.push(json!({
                        "name": format!("master_effect_{device_type}_set"),
                        "args": {
                            "device_ref": {"mode": "query", "query": display_name},
                            "parameter_key": key,
                            "value": num,
                        },
                    }));
                }
            }
        }
    }
    Ok(steps)
}

fn lexical_normalize(path_str: &str) -> String {
    let mut normalized = PathBuf::new();
    for component in Path::new(path_str).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    pystr::path_str(&normalized.to_string_lossy())
}

fn latest_report(
    manifest: &Map<String, Value>,
    kind: &str,
    source_audio_path: Option<&str>,
) -> Result<Option<Map<String, Value>>, Stop> {
    let Some(reports) = manifest.get("analysis_reports").and_then(Value::as_array) else {
        return Ok(None);
    };
    let mut matching: Vec<&Map<String, Value>> = Vec::new();
    for item in reports {
        let Some(obj) = item.as_object() else {
            continue;
        };
        if obj.get("kind").and_then(Value::as_str) != Some(kind) {
            continue;
        }
        if let Some(target_src) = source_audio_path {
            let item_src = obj
                .get("source_audio_path")
                .and_then(Value::as_str)
                .unwrap_or("");
            let expanded_item_src = expanduser(item_src).unwrap_or_else(|_| item_src.to_string());
            let matches = match resolve_path_strict_false(&expanded_item_src) {
                Ok(resolved) => resolved == target_src,
                Err(_) => {
                    expanded_item_src == target_src
                        || lexical_normalize(&expanded_item_src) == lexical_normalize(target_src)
                }
            };
            if !matches {
                continue;
            }
        }
        matching.push(obj);
    }
    if matching.is_empty() {
        return Ok(None);
    }
    matching.sort_by(|a, b| {
        let ca = a.get("created_at").and_then(Value::as_str).unwrap_or("");
        let cb = b.get("created_at").and_then(Value::as_str).unwrap_or("");
        ca.cmp(cb)
    });
    Ok(matching.last().map(|&m| m.clone()))
}

fn load_report_payload(
    report: Option<&Map<String, Value>>,
) -> Result<Option<Map<String, Value>>, Stop> {
    let Some(report) = report else {
        return Ok(None);
    };
    let path_raw = report.get("path").and_then(Value::as_str).unwrap_or("");
    let path_str = expanduser(path_raw)?;
    let path = Path::new(&path_str);
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path).map_err(|_| Stop::Fallback)?;
    let value: Value = serde_json::from_str(&raw).map_err(|_| Stop::Fallback)?;
    Ok(value.as_object().cloned())
}

fn planning_warnings(
    manifest: &Map<String, Value>,
    targets: &Map<String, Value>,
) -> Result<Vec<Value>, Stop> {
    let mut warnings = Vec::new();
    let latest_loudness = latest_report(manifest, "loudness", None)?;
    let Some(payload) = load_report_payload(latest_loudness.as_ref())? else {
        return Ok(warnings);
    };
    if let (Some(tp), Some(ceiling)) = (
        payload.get("true_peak_dbtp").and_then(py_number_f64),
        targets.get("true_peak_dbtp_max").and_then(py_number_f64),
    ) && tp >= ceiling - 0.5
    {
        warnings.push(json!({
            "scope": "master",
            "code": "limited_true_peak_headroom",
            "message": "True peak is close to ceiling; do not add global gain",
        }));
    }
    if let (Some(crest), Some(crest_min)) = (
        payload.get("crest_db").and_then(py_number_f64),
        targets.get("crest_db_min").and_then(py_number_f64),
    ) && crest < crest_min
    {
        warnings.push(json!({
            "scope": "mix",
            "code": "crest_low",
            "message": "Crest factor is low; avoid stronger bus compression or limiting",
        }));
    }
    Ok(warnings)
}

pub fn plan_chain(
    project: &str,
    target_profile: Option<&str>,
    chain: &str,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let mut targets = match manifest.get("mastering_targets").and_then(Value::as_object) {
        Some(obj) if !obj.is_empty() => obj.clone(),
        _ => profile_targets(target_profile.unwrap_or("anime-club-demo"))?,
    };
    if let Some(tp) = target_profile
        && targets.get("profile").and_then(Value::as_str) != Some(tp)
    {
        targets = profile_targets(tp)?;
        manifest.insert(
            "mastering_targets".to_string(),
            Value::Object(targets.clone()),
        );
    }

    let mut devices = Vec::new();
    for raw in chain.split(',') {
        let name = pystr::strip(raw);
        if !name.is_empty() {
            devices.push(planned_device(name, &targets)?);
        }
    }
    let warnings = planning_warnings(&manifest, &targets)?;
    let profile_label = targets
        .get("profile")
        .and_then(Value::as_str)
        .unwrap_or(target_profile.unwrap_or("anime-club-demo"));

    let plan = output::object(json!({
        "status": "planned",
        "target_profile": profile_label,
        "created_at": now_iso_utc(),
        "devices": devices,
        "warnings": warnings,
    }));
    let steps = plan_steps(&plan)?;
    manifest.insert("master_chain_plan".to_string(), Value::Object(plan.clone()));
    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "master_chain_plan": Value::Object(plan),
        "steps": steps,
    })))
}

pub fn apply_chain_plan(
    manifest: &Map<String, Value>,
    dry_run: bool,
) -> Result<Map<String, Value>, Stop> {
    let Some(plan) = manifest.get("master_chain_plan").and_then(Value::as_object) else {
        return Err(remix_error(
            "master_chain_plan is missing",
            "Run 'ableton-cli remix mastering plan' before apply.",
        )
        .into());
    };
    let steps = plan_steps(plan)?;
    Ok(output::object(json!({
        "dry_run": dry_run,
        "step_count": steps.len(),
        "steps": steps,
    })))
}

/// Point each set step at the device its preceding append inserts on main.
pub fn pin_steps_to_inserted_devices(steps: &[Value], existing_device_count: i64) -> Vec<Value> {
    // A name query matches older devices of the same kind, so target the new index instead.
    let mut inserted = existing_device_count - 1;
    steps
        .iter()
        .map(|step| {
            let mut step = step.clone();
            if step["name"] == "device_insert" {
                inserted += 1;
            } else {
                step["args"]["device_ref"] = json!({"mode": "index", "index": inserted});
            }
            step
        })
        .collect()
}

pub fn mark_chain_applied(
    project: &str,
    batch_result: Map<String, Value>,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let Some(mut plan) = manifest
        .get("master_chain_plan")
        .and_then(Value::as_object)
        .cloned()
    else {
        return Err(remix_error(
            "master_chain_plan is missing",
            "Run 'ableton-cli remix mastering plan' before apply.",
        )
        .into());
    };
    plan.insert("status".to_string(), json!("applied"));
    plan.insert("applied_at".to_string(), json!(now_iso_utc()));
    plan.insert("batch_result".to_string(), Value::Object(batch_result));
    manifest.insert("master_chain_plan".to_string(), Value::Object(plan.clone()));
    save_manifest(&manifest_path, &manifest)?;
    Ok(plan)
}

fn qa_loudness(
    payload: &Map<String, Value>,
    targets: &Map<String, Value>,
    errors: &mut Vec<Value>,
    warnings: &mut Vec<Value>,
) {
    let clipping_nonzero = match payload.get("clipping_sample_count") {
        None => false,
        Some(v) => py_number_f64(v).is_none_or(|n| n != 0.0),
    };
    if clipping_nonzero {
        errors.push(json!({
            "code": "clipping",
            "message": "Render contains clipped samples",
        }));
    }
    if let (Some(tp_val), Some(ceil_val)) = (
        payload.get("true_peak_dbtp"),
        targets.get("true_peak_dbtp_max"),
    ) && let (Some(tp), Some(ceil)) = (py_number_f64(tp_val), py_number_f64(ceil_val))
        && tp > ceil
    {
        errors.push(json!({
            "code": "true_peak_over_target",
            "message": format!(
                "true_peak_dbtp {} exceeds target {}",
                py_number_str(tp_val),
                py_number_str(ceil_val)
            ),
        }));
    }
    if let (Some(integrated), Some(target_lufs)) = (
        payload.get("integrated_lufs").and_then(py_number_f64),
        targets.get("integrated_lufs").and_then(py_number_f64),
    ) && (integrated - target_lufs).abs() > 2.0
    {
        warnings.push(json!({
            "code": "integrated_lufs_outside_profile",
            "message": "Integrated LUFS is outside target profile tolerance",
        }));
    }
    if let (Some(crest), Some(crest_min)) = (
        payload.get("crest_db").and_then(py_number_f64),
        targets.get("crest_db_min").and_then(py_number_f64),
    ) && crest < crest_min
    {
        warnings.push(json!({
            "code": "crest_low",
            "message": "Crest factor is below target minimum",
        }));
    }
}

fn qa_spectrum(payload: &Map<String, Value>, warnings: &mut Vec<Value>) {
    if let Some(items) = payload.get("warnings").and_then(Value::as_array) {
        for warning in items {
            if let Some(obj) = warning.as_object() {
                let code = obj
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("spectrum_warning");
                let message = obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Spectrum profile warning");
                warnings.push(json!({ "code": code, "message": message }));
            }
        }
    }
    if let Some(stereo) = payload.get("stereo").and_then(Value::as_object)
        && stereo.get("mono_low_end_risk") == Some(&Value::Bool(true))
    {
        warnings.push(json!({
            "code": "mono_low_end_risk",
            "message": "Stereo correlation indicates mono risk",
        }));
    }
}

pub fn run_mastering_qa(
    project: &str,
    render: Option<&str>,
    strict: bool,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let manifest = load_manifest(&manifest_path)?;
    let mut errors: Vec<Value> = Vec::new();
    let mut warnings: Vec<Value> = Vec::new();
    let targets = manifest
        .get("mastering_targets")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let render_path = match render {
        Some(r) => Some(resolve_path_strict_false(&expanduser(r)?)?),
        None => None,
    };
    if let Some(ref rp) = render_path
        && !Path::new(rp).exists()
    {
        errors.push(json!({
            "code": "missing_render",
            "message": format!("Render file not found: {rp}"),
        }));
    }

    let latest_loudness = latest_report(&manifest, "loudness", render_path.as_deref())?;
    let latest_spectrum = latest_report(&manifest, "spectrum", render_path.as_deref())?;
    if render_path.is_some() && latest_loudness.is_none() {
        errors.push(json!({
            "code": "missing_loudness_report",
            "message": "No loudness report for render",
        }));
    }
    if render_path.is_some() && latest_spectrum.is_none() {
        warnings.push(json!({
            "code": "missing_spectrum_report",
            "message": "No spectrum report for render",
        }));
    }

    if let Some(loudness_payload) = load_report_payload(latest_loudness.as_ref())? {
        qa_loudness(&loudness_payload, &targets, &mut errors, &mut warnings);
    }
    if let Some(spectrum_payload) = load_report_payload(latest_spectrum.as_ref())? {
        qa_spectrum(&spectrum_payload, &mut warnings);
    }

    match manifest.get("master_chain_plan").and_then(Value::as_object) {
        None => {
            errors.push(json!({
                "code": "missing_master_chain_plan",
                "message": "No master chain plan",
            }));
        }
        Some(plan) => {
            let has_limiter =
                plan.get("devices")
                    .and_then(Value::as_array)
                    .is_some_and(|devices| {
                        devices
                            .iter()
                            .any(|d| d.get("type").and_then(Value::as_str) == Some("limiter"))
                    });
            if !has_limiter {
                errors.push(json!({
                    "code": "missing_limiter",
                    "message": "Master chain has no limiter",
                }));
            }
            let status = plan.get("status").and_then(Value::as_str).unwrap_or("");
            if strict && status != "applied" && status != "intentional_skip" {
                errors.push(json!({
                    "code": "master_chain_not_applied",
                    "message": "Master chain plan has not been applied or intentionally skipped",
                }));
            }
        }
    }

    Ok(output::object(json!({
        "project": manifest_path,
        "strict": strict,
        "ok": errors.is_empty(),
        "errors": errors,
        "warnings": warnings,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remix::manifest::init_manifest;
    use std::path::PathBuf;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-mastering-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pin_steps_to_inserted_devices_targets_the_new_devices_not_older_ones() {
        let plan = output::object(json!({
            "devices": [
                {"type": "utility", "parameters": {"gain": 0.0, "width": 1.0}},
                {"type": "eq8", "parameters": []},
                {"type": "compressor", "parameters": {}},
                {"type": "limiter", "parameters": {"ceiling": 0.971429}},
            ]
        }));
        let steps = plan_steps(&plan).ok().unwrap();
        let set_indexes = |existing: i64| -> Vec<(String, i64)> {
            pin_steps_to_inserted_devices(&steps, existing)
                .iter()
                .filter(|step| step["name"] != "device_insert")
                .map(|step| {
                    (
                        step["name"].as_str().unwrap().to_string(),
                        step["args"]["device_ref"]["index"].as_i64().unwrap(),
                    )
                })
                .collect()
        };
        let expect = |utility: i64, limiter: i64| {
            vec![
                ("master_effect_utility_set".to_string(), utility),
                ("master_effect_utility_set".to_string(), utility),
                ("master_effect_limiter_set".to_string(), limiter),
            ]
        };

        assert_eq!(set_indexes(0), expect(0, 3));
        // A main track that already holds a Utility: only the newly appended devices change.
        assert_eq!(set_indexes(1), expect(1, 4));
        assert_eq!(
            steps[1]["args"]["device_ref"],
            json!({"mode": "query", "query": "Utility"})
        );
    }

    #[test]
    fn mastering_qa_matches_a_render_given_through_another_path() {
        let dir = temp_dir("symlink");
        let source = dir.join("source.wav");
        let render = dir.join("render.wav");
        fs::write(&source, b"audio").unwrap();
        fs::write(&render, b"audio").unwrap();
        let manifest_path = init_manifest(
            source.to_str().unwrap(),
            dir.join("proj").to_str().unwrap(),
            "unspecified",
        )
        .ok()
        .unwrap();
        plan_chain(&manifest_path, None, "limiter").ok().unwrap();

        let link = dir.join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let report_path = dir.join("l.json");
        fs::write(
            &report_path,
            json!({
                "path": link.join("render.wav").to_str().unwrap(),
                "integrated_lufs": -14.0,
                "true_peak_dbtp": -1.5,
                "crest_db": 6.0,
                "clipping_sample_count": 0,
            })
            .to_string(),
        )
        .unwrap();
        add_report(&manifest_path, "loudness", report_path.to_str().unwrap())
            .ok()
            .unwrap();

        let weird_render = dir.join("proj").join("..").join("render.wav");
        let qa = run_mastering_qa(&manifest_path, Some(weird_render.to_str().unwrap()), false)
            .ok()
            .unwrap();
        let codes: Vec<&str> = qa["errors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["code"].as_str())
            .collect();
        assert!(!codes.contains(&"missing_render"));
        assert!(!codes.contains(&"missing_loudness_report"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mastering_plan_report_and_qa_flow() {
        let dir = temp_dir("flow");
        let source = dir.join("source.wav");
        let render = dir.join("render.wav");
        fs::write(&source, b"audio").unwrap();
        fs::write(&render, b"audio").unwrap();

        let proj_dir = dir.join("proj");
        let manifest_path = init_manifest(
            source.to_str().unwrap(),
            proj_dir.to_str().unwrap(),
            "private_test",
        )
        .ok()
        .unwrap();

        let report_path = dir.join("loud.json");
        fs::write(
            &report_path,
            json!({
                "path": render.to_str().unwrap(),
                "integrated_lufs": -14.0,
                "true_peak_dbtp": -0.2,
                "crest_db": 6.0,
                "clipping_sample_count": 2,
            })
            .to_string(),
        )
        .unwrap();

        set_targets(
            &manifest_path,
            "anime-club-demo",
            None,
            Some(-1.0),
            None,
            None,
            None,
            None,
            None,
        )
        .ok()
        .unwrap();
        add_report(&manifest_path, "loudness", report_path.to_str().unwrap())
            .ok()
            .unwrap();
        plan_chain(&manifest_path, Some("anime-club-demo"), "utility,limiter")
            .ok()
            .unwrap();

        let qa = run_mastering_qa(&manifest_path, Some(render.to_str().unwrap()), true)
            .ok()
            .unwrap();
        assert_eq!(qa["ok"], false);
        let codes: Vec<&str> = qa["errors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["code"].as_str())
            .collect();
        assert!(codes.contains(&"clipping"));
        assert!(codes.contains(&"true_peak_over_target"));
        assert!(codes.contains(&"master_chain_not_applied"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn latest_report_handles_a_broken_symlink_source_without_failing() {
        let dir = temp_dir("broken-symlink-report");
        let link = dir.join("broken.wav");
        std::os::unix::fs::symlink(dir.join("missing.wav"), &link).unwrap();
        let manifest = output::object(json!({
            "analysis_reports": [{
                "kind": "loudness",
                "source_audio_path": link.to_str().unwrap(),
                "created_at": "2026-01-01T00:00:00Z",
                "path": dir.join("report.json").to_str().unwrap(),
            }]
        }));

        let matched = latest_report(&manifest, "loudness", link.to_str())
            .ok()
            .unwrap();
        assert!(matched.is_some());

        let other = dir.join("other.wav");
        let skipped = latest_report(&manifest, "loudness", Some(other.to_str().unwrap()))
            .ok()
            .unwrap();
        assert!(skipped.is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
