//! Vocal chop drum-rack slice plan builder, as in `src/ableton_cli/remix/vocal_chop.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;
use crate::pystr;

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
    let target_track_key = target_track
        .filter(|value| !value.is_empty())
        .unwrap_or("vocal_chop");
    let target_track_index = track_refs
        .and_then(|refs| refs.get(target_track_key))
        .and_then(strict_int);
    if target_track.is_some() && target_track_index.is_none() {
        return Err(remix_error(
            format!(
                "ableton_track_refs has no track index for {}",
                pystr::repr_str(target_track.unwrap_or(""))
            ),
            "Add the ref to ableton_track_refs in the manifest, or drop --target-track.",
        )
        .into());
    }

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
            "ableton-cli-vocal-chop-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn vocal_chop_rejects_an_unknown_explicit_target_track() {
        let dir = temp_dir("target");
        let source = dir.join("vocal.wav");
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
        let mut manifest = load_manifest(&manifest_path).ok().unwrap();
        manifest.insert(
            "sections".to_string(),
            json!([{"name": "chorus", "start_bar": 1, "end_bar": 8}]),
        );
        save_manifest(&manifest_path, &manifest).ok().unwrap();

        let err = build_vocal_chop(
            &manifest_path,
            "vocal",
            "chorus",
            "1/8",
            Some("chops"),
            false,
        )
        .expect_err("expected missing target track error");
        let Stop::Error(err) = err else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert!(err.message.contains("no track index for 'chops'"));

        let mut manifest = load_manifest(&manifest_path).ok().unwrap();
        manifest.insert("ableton_track_refs".to_string(), json!({"chops": 4}));
        save_manifest(&manifest_path, &manifest).ok().unwrap();
        let result = build_vocal_chop(
            &manifest_path,
            "vocal",
            "chorus",
            "1/8",
            Some("chops"),
            false,
        )
        .ok()
        .unwrap();
        assert_eq!(result["args"]["target_track"], 4);
        let _ = fs::remove_dir_all(&dir);
    }
}
