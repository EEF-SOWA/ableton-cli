//! Audio asset registry management, as in `src/ableton_cli/remix/assets.py`.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;
use crate::pystr;

use super::manifest::{
    expanduser, is_absolute_posix, load_manifest, remix_error, resolve_manifest_path,
    resolve_path_strict_false, save_manifest,
};

const STEM_ROLES: [&str; 5] = ["vocal", "instrumental", "drums", "bass", "other"];

fn asset_id(role: &str, path_str: &str) -> String {
    let safe_role = pystr::strip(role).to_lowercase().replace(' ', "_");
    let filename = Path::new(path_str)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    format!("{safe_role}:{filename}")
}

fn normalized_asset(role: &str, path: &str) -> Result<Map<String, Value>, Stop> {
    let parsed_role = pystr::strip(role).to_lowercase();
    if parsed_role.is_empty() {
        return Err(remix_error("role must not be empty", "Pass a role such as vocal.").into());
    }
    let parsed_path = expanduser(path)?;
    if !is_absolute_posix(&parsed_path) {
        return Err(remix_error(
            format!(
                "asset path must be absolute, got {}",
                pystr::repr_str(&parsed_path)
            ),
            "Pass an absolute path to --path.",
        )
        .into());
    }
    let resolved = resolve_path_strict_false(&parsed_path)?;
    Ok(output::object(json!({
        "id": asset_id(&parsed_role, &resolved),
        "role": parsed_role,
        "path": resolved,
    })))
}

pub fn add_asset(project: &str, role: &str, path: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let asset = normalized_asset(role, path)?;
    let asset_id_val = asset.get("id").and_then(Value::as_str).unwrap_or("");
    let asset_role_val = asset.get("role").and_then(Value::as_str).unwrap_or("");

    let mut assets: Vec<Value> = manifest
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.get("id").and_then(Value::as_str) != Some(asset_id_val))
        .collect();
    assets.push(Value::Object(asset.clone()));
    manifest.insert("assets".to_string(), Value::Array(assets));

    if STEM_ROLES.contains(&asset_role_val) {
        let mut stems: Vec<Value> = manifest
            .get("stems")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|item| item.get("id").and_then(Value::as_str) != Some(asset_id_val))
            .collect();
        let mut stem_obj = asset.clone();
        stem_obj.insert("source".to_string(), json!("asset_registry"));
        stem_obj.insert("quality".to_string(), Value::Null);
        stems.push(Value::Object(stem_obj));
        manifest.insert("stems".to_string(), Value::Array(stems));
    }

    save_manifest(&manifest_path, &manifest)?;
    Ok(asset)
}

pub fn remove_asset(project: &str, role: &str, path: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path)?;
    let asset = normalized_asset(role, path)?;
    let asset_id_val = asset.get("id").and_then(Value::as_str).unwrap_or("");

    let existing_assets = manifest
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let before = existing_assets.len();
    let kept_assets: Vec<Value> = existing_assets
        .into_iter()
        .filter(|item| item.get("id").and_then(Value::as_str) != Some(asset_id_val))
        .collect();
    let removed = before - kept_assets.len();
    manifest.insert("assets".to_string(), Value::Array(kept_assets));

    let kept_stems: Vec<Value> = manifest
        .get("stems")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|item| item.get("id").and_then(Value::as_str) != Some(asset_id_val))
        .collect();
    manifest.insert("stems".to_string(), Value::Array(kept_stems));

    save_manifest(&manifest_path, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path,
        "removed": removed,
        "asset": Value::Object(asset),
    })))
}

pub fn list_assets(project: &str) -> Result<Vec<Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let manifest = load_manifest(&manifest_path)?;
    Ok(manifest
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

pub fn find_asset(manifest: &Map<String, Value>, role: &str) -> Result<Map<String, Value>, Stop> {
    let parsed_role = pystr::strip(role).to_lowercase();
    if let Some(assets) = manifest.get("assets").and_then(Value::as_array) {
        for asset in assets {
            if asset.get("role").and_then(Value::as_str) == Some(parsed_role.as_str())
                && let Some(obj) = asset.as_object()
            {
                return Ok(obj.clone());
            }
        }
    }
    Err(remix_error(
        format!("asset role not found: {parsed_role}"),
        "Register it with 'audio asset add' first.",
    )
    .into())
}
