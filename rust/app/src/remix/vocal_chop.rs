//! Vocal chop drum-rack slice plan builder, as in `src/ableton_cli/remix/vocal_chop.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;

use super::assets::find_asset;
use super::manifest::{load_manifest, remix_error, resolve_manifest_path, save_manifest};

fn strict_int(value: &Value) -> Option<i64> {
    if value.is_boolean() {
        None
    } else {
        value.as_i64()
    }
}

pub fn build_vocal_chop(
    project: &str,
    source: &str,
    section: &str,
    slice_grid: &str,
    target_track: Option<&str>,
    create_trigger: bool,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let asset = find_asset(&manifest, source)?;
    let section_payload = manifest
        .get("sections")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("name").and_then(Value::as_str) == Some(section))
        })
        .cloned();
    let Some(section_payload) = section_payload else {
        return Err(remix_error(
            format!("section not found: {section}"),
            "Import it with 'audio sections import' first.",
        )
        .into());
    };

    let track_refs = manifest
        .get("ableton_track_refs")
        .and_then(Value::as_object);
    let source_track = track_refs
        .and_then(|refs| refs.get(source))
        .and_then(strict_int);
    let target_track_key = target_track.unwrap_or("vocal_chop");
    let target_track_index = track_refs
        .and_then(|refs| refs.get(target_track_key))
        .and_then(strict_int);

    let mut step_args = output::object(json!({
        "source_path": asset.get("path").cloned().unwrap_or(Value::Null),
        "grid": slice_grid,
        "start_pad": 0,
        "create_trigger_clip": create_trigger,
    }));
    if let Some(st) = source_track {
        step_args.insert("source_track".to_string(), json!(st));
    }
    if let Some(tt) = target_track_index {
        step_args.insert("target_track".to_string(), json!(tt));
    }
    if create_trigger {
        step_args.insert("trigger_clip_slot".to_string(), json!(0));
    }

    let result = output::object(json!({
        "project": manifest_path,
        "command": "clip_cut_to_drum_rack",
        "source": source,
        "section": section_payload,
        "slice": slice_grid,
        "target_track": target_track,
        "create_trigger": create_trigger,
        "args": Value::Object(step_args),
    }));

    let mut generated = manifest
        .get("generated_assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    generated.push(json!({
        "kind": "vocal_chop_plan",
        "source_role": source,
        "section": section,
        "slice": slice_grid,
    }));
    manifest.insert("generated_assets".to_string(), Value::Array(generated));
    save_manifest(&manifest_path, &manifest)?;
    Ok(result)
}
