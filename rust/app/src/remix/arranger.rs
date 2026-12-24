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
const DEFAULT_TRACK_INDEX: i64 = 2;
// What generate_plan writes; a manifest is an editable file, so nothing else may reach Live.
const PLAN_STEP_NAME: &str = "arrangement_clip_create";

fn py_repr_value(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                pystr::format_py_float(f)
            } else {
                n.to_string()
            }
        }
        Some(Value::String(s)) => pystr::repr_str(s),
        Some(other) => other.to_string(),
    }
}

fn target_track(
    manifest: &Map<String, Value>,
    asset_role: &str,
) -> Result<(i64, Vec<Value>), Stop> {
    let track_refs = manifest
        .get("ableton_track_refs")
        .and_then(Value::as_object);
    let track_value = track_refs
        .and_then(|refs| match refs.get(asset_role) {
            Some(value) => Some(value),
            None => refs.get("default_audio_track"),
        })
        .filter(|value| !value.is_null());
    let Some(track_value) = track_value else {
        let message = format!(
            "No track is set for {}, so the plan targets track index {DEFAULT_TRACK_INDEX}. \
             Set ableton_track_refs.{asset_role} in the manifest to change it.",
            pystr::repr_str(asset_role)
        );
        return Ok((
            DEFAULT_TRACK_INDEX,
            vec![json!({"code": "default_target_track", "message": message})],
        ));
    };
    match track_value.as_i64().filter(|value| *value >= 0) {
        Some(track) => Ok((track, Vec::new())),
        None => Err(remix_error(
            format!(
                "ableton_track_refs has no valid track index for {}: {}",
                pystr::repr_str(asset_role),
                py_repr_value(Some(track_value))
            ),
            "Use a 0-based track index such as 2.",
        )
        .into()),
    }
}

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

    let (track, warnings) = target_track(&manifest, asset_role)?;
    let audio_path = primary_asset
        .get("path")
        .and_then(Value::as_str)
        .ok_or(Stop::Fallback)?;

    let mut steps = Vec::with_capacity(planned_sections.len());
    for section in &planned_sections {
        let label = section.get("name").cloned().unwrap_or(Value::Null);
        steps.push(json!({
            "name": PLAN_STEP_NAME,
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
        "warnings": warnings,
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
    let steps = match plan.get("steps") {
        None => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => {
            return Err(remix_error(
                "arrangement_plan.steps must be a list",
                "Run 'ableton-cli remix plan' again.",
            )
            .into());
        }
    };
    for (index, step) in steps.iter().enumerate() {
        let name = step.as_object().and_then(|obj| obj.get("name"));
        if !matches!(name, Some(Value::String(s)) if s == PLAN_STEP_NAME) {
            return Err(remix_error(
                format!(
                    "arrangement_plan step {index} is not allowed: {}",
                    py_repr_value(name)
                ),
                format!(
                    "remix apply runs only {PLAN_STEP_NAME} steps. Run 'ableton-cli remix plan' again."
                ),
            )
            .into());
        }
    }
    Ok(output::object(json!({
        "style": plan.get("style").cloned().unwrap_or(Value::Null),
        "step_count": steps.len(),
        "steps": steps,
        "warnings": plan.get("warnings").cloned().unwrap_or_else(|| json!([])),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remix::assets::add_asset;
    use crate::remix::manifest::{init_manifest, load_manifest, save_manifest};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-arranger-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project_with_vocal(label: &str) -> (PathBuf, String) {
        let dir = temp_dir(label);
        let source = dir.join("song.wav");
        fs::write(&source, b"audio").unwrap();
        let manifest_path = init_manifest(
            source.to_str().unwrap(),
            dir.join("proj").to_str().unwrap(),
            "unspecified",
        )
        .ok()
        .unwrap();
        add_asset(&manifest_path, "vocal", source.to_str().unwrap())
            .ok()
            .unwrap();
        (dir, manifest_path)
    }

    fn edit_refs(manifest_path: &str, refs: Value) {
        let mut manifest = load_manifest(manifest_path).ok().unwrap();
        manifest.insert("ableton_track_refs".to_string(), refs);
        save_manifest(manifest_path, &manifest).ok().unwrap();
    }

    #[test]
    fn plan_warns_about_the_default_track_and_rejects_a_bad_ref() {
        let (dir, manifest_path) = project_with_vocal("plan");
        let plan = generate_plan(&manifest_path, "anime-club", None, "full")
            .ok()
            .unwrap();
        assert_eq!(plan["steps"][0]["args"]["track"], 2);
        let codes: Vec<&str> = plan["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w["code"].as_str())
            .collect();
        assert_eq!(codes, vec!["default_target_track"]);

        edit_refs(&manifest_path, json!({"vocal": 5}));
        let plan = generate_plan(&manifest_path, "anime-club", None, "full")
            .ok()
            .unwrap();
        assert_eq!(plan["steps"][0]["args"]["track"], 5);
        assert_eq!(plan["warnings"], json!([]));

        edit_refs(&manifest_path, json!({"vocal": "Lead"}));
        let err = generate_plan(&manifest_path, "anime-club", None, "full")
            .expect_err("expected invalid track ref");
        let Stop::Error(err) = err else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert!(err.message.contains("no valid track index"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_only_allows_arrangement_clip_create_steps_and_surfaces_warnings() {
        let (dir, manifest_path) = project_with_vocal("apply");
        generate_plan(&manifest_path, "anime-club", None, "full")
            .ok()
            .unwrap();
        let mut manifest = load_manifest(&manifest_path).ok().unwrap();
        let planned = planned_steps(&manifest).ok().unwrap();
        let codes: Vec<&str> = planned["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|w| w["code"].as_str())
            .collect();
        assert_eq!(codes, vec!["default_target_track"]);

        for bad_steps in [
            json!([{"name": "tracks_delete", "args": {"track": 0}}]),
            json!([5]),
        ] {
            manifest.insert("arrangement_plan".to_string(), json!({"steps": bad_steps}));
            let err = planned_steps(&manifest).expect_err("expected disallowed step");
            let Stop::Error(err) = err else {
                panic!("expected Stop::Error");
            };
            assert_eq!(err.code, "INVALID_ARGUMENT");
        }

        manifest.insert("arrangement_plan".to_string(), json!({"steps": "x"}));
        let err = planned_steps(&manifest).expect_err("expected non-list steps");
        let Stop::Error(err) = err else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert!(err.message.contains("must be a list"));
        let _ = fs::remove_dir_all(&dir);
    }
}
