//! Remix arrangement planning and export plan, as in `src/ableton_cli/remix/arranger.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;
use crate::pystr;

use super::assets::find_asset;
use super::manifest::{
    expanduser, is_absolute_posix, load_manifest, remix_error, resolve_manifest_path,
    resolve_path_strict_false, save_manifest,
};
use super::templates::template_sections;

const BEATS_PER_BAR: f64 = 4.0;

fn section_length_beats(section: &Value) -> Result<f64, Stop> {
    let start = section
        .get("start_bar")
        .and_then(Value::as_i64)
        .ok_or(Stop::Fallback)?;
    let end = section
        .get("end_bar")
        .and_then(Value::as_i64)
        .ok_or(Stop::Fallback)?;
    Ok((end - start + 1) as f64 * BEATS_PER_BAR)
}

fn section_start_beat(section: &Value) -> Result<f64, Stop> {
    let start = section
        .get("start_bar")
        .and_then(Value::as_i64)
        .ok_or(Stop::Fallback)?;
    Ok((start - 1) as f64 * BEATS_PER_BAR)
}

pub fn generate_plan(
    project: &str,
    style: &str,
    bars: Option<&str>,
    length: &str,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let source_sections = manifest
        .get("sections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let planned_sections = if !source_sections.is_empty() && bars.is_none() {
        source_sections
    } else {
        template_sections(style, bars)?
    };

    let (asset_role, primary_asset) = match find_asset(&manifest, "instrumental") {
        Ok(asset) => ("instrumental", asset),
        Err(Stop::Error(_)) => ("vocal", find_asset(&manifest, "vocal")?),
        Err(Stop::Fallback) => return Err(Stop::Fallback),
    };

    let track_refs = manifest
        .get("ableton_track_refs")
        .and_then(Value::as_object);
    let track = track_refs
        .and_then(|refs| {
            refs.get(asset_role)
                .or_else(|| refs.get("default_audio_track"))
        })
        .and_then(Value::as_i64)
        .unwrap_or(2);
    let audio_path = primary_asset
        .get("path")
        .and_then(Value::as_str)
        .ok_or(Stop::Fallback)?;

    let mut steps = Vec::with_capacity(planned_sections.len());
    for section in &planned_sections {
        let label = section.get("name").cloned().unwrap_or(Value::Null);
        steps.push(json!({
            "name": "arrangement_clip_create",
            "args": {
                "track": track,
                "start_time": section_start_beat(section)?,
                "length": section_length_beats(section)?,
                "audio_path": audio_path,
            },
            "label": label,
        }));
    }

    let plan = output::object(json!({
        "style": style,
        "length": length,
        "sections": planned_sections,
        "asset_role": asset_role,
        "steps": steps,
        "step_count": steps.len(),
    }));
    manifest.insert("arrangement_plan".to_string(), Value::Object(plan.clone()));
    save_manifest(&manifest_path, &manifest)?;
    Ok(plan)
}

pub fn planned_steps(manifest: &Map<String, Value>) -> Result<Map<String, Value>, Stop> {
    let Some(plan) = manifest.get("arrangement_plan").and_then(Value::as_object) else {
        return Err(remix_error(
            "arrangement_plan is missing",
            "Run 'ableton-cli remix plan' before apply.",
        )
        .into());
    };
    let steps = plan
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(output::object(json!({
        "style": plan.get("style").cloned().unwrap_or(Value::Null),
        "step_count": steps.len(),
        "steps": steps,
    })))
}

pub fn export_plan(project: &str, target: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let manifest = load_manifest(&manifest_path)?;
    let target_path = expanduser(target)?;
    if !is_absolute_posix(&target_path) {
        return Err(remix_error(
            format!(
                "target must be absolute, got {}",
                pystr::repr_str(&target_path)
            ),
            "Pass an absolute path to --target.",
        )
        .into());
    }
    let resolved_target = resolve_path_strict_false(&target_path)?;
    let step_count = manifest
        .get("arrangement_plan")
        .and_then(Value::as_object)
        .and_then(|p| p.get("steps"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);

    Ok(output::object(json!({
        "project": manifest_path,
        "target": resolved_target,
        "can_export_via_live_api": false,
        "manual_steps": [
            "Open Ableton Live Export Audio/Video.",
            "Set the render range to the planned arrangement.",
            "Render to the target path.",
        ],
        "arrangement_step_count": step_count,
    })))
}
