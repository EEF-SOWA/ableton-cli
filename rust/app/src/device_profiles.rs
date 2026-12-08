//! Named device-parameter aliases learned from Live, as in `src/ableton_cli/device_profiles.py`.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::config;
use crate::errors::Stop;
use crate::pystr;

const ENV_OVERRIDE: &str = "ABLETON_CLI_DEVICE_PROFILES";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AliasEntry {
    pub class_name: String,
    pub device_name: String,
    pub parameter_index: i64,
    pub parameter_name: String,
}

impl AliasEntry {
    fn to_sorted_json(&self) -> Value {
        // Keys in alphabetical order matching Python `sort_keys=True`.
        json!({
            "class_name": self.class_name,
            "device_name": self.device_name,
            "parameter_index": self.parameter_index,
            "parameter_name": self.parameter_name,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceProfileError(pub String);

impl std::fmt::Display for DeviceProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn profile_path() -> Result<PathBuf, Stop> {
    if let Some(override_path) = std::env::var_os(ENV_OVERRIDE) {
        let text = override_path.into_string().map_err(|_| Stop::Fallback)?;
        if !text.is_empty() {
            return Ok(PathBuf::from(pystr::path_str(&text)));
        }
    }
    let config_file = config::default_config_path()?;
    let dir = Path::new(&config_file).parent().ok_or(Stop::Fallback)?;
    Ok(dir.join("device_profiles.json"))
}

pub fn load_aliases_from(path: &Path) -> Result<BTreeMap<String, AliasEntry>, DeviceProfileError> {
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let raw_text = fs::read_to_string(path).map_err(|_| {
        DeviceProfileError(format!(
            "device profile {} is not valid JSON",
            path.display()
        ))
    })?;
    let payload: serde_json::Value = serde_json::from_str(&raw_text).map_err(|_| {
        DeviceProfileError(format!(
            "device profile {} is not valid JSON",
            path.display()
        ))
    })?;
    let Some(root) = payload.as_object() else {
        return Err(DeviceProfileError(format!(
            "device profile {} has no aliases object",
            path.display()
        )));
    };
    let aliases_val = root.get("aliases");
    let aliases_obj = match aliases_val {
        None | Some(serde_json::Value::Null) => return Ok(BTreeMap::new()),
        Some(serde_json::Value::Object(map)) => map,
        Some(_) => {
            return Err(DeviceProfileError(format!(
                "device profile {} has no aliases object",
                path.display()
            )));
        }
    };

    let mut aliases = BTreeMap::new();
    for (raw_name, entry) in aliases_obj {
        aliases.insert(
            raw_name.clone(),
            validated_alias_entry(raw_name, entry, path)?,
        );
    }
    Ok(aliases)
}

fn validated_alias_entry(
    raw_name: &str,
    entry: &serde_json::Value,
    path: &Path,
) -> Result<AliasEntry, DeviceProfileError> {
    let Some(obj) = entry.as_object() else {
        return Err(DeviceProfileError(format!(
            "alias {} in {} is not an object",
            pystr::repr_str(raw_name),
            path.display()
        )));
    };
    let req_str = |key: &str| -> Option<String> {
        obj.get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let (Some(device_name), Some(class_name), Some(parameter_name)) = (
        req_str("device_name"),
        req_str("class_name"),
        req_str("parameter_name"),
    ) else {
        return Err(DeviceProfileError(format!(
            "alias {} in {} is incomplete",
            pystr::repr_str(raw_name),
            path.display()
        )));
    };
    let Some(parameter_index) = obj
        .get("parameter_index")
        .and_then(|v| if v.is_boolean() { None } else { v.as_i64() })
    else {
        return Err(DeviceProfileError(format!(
            "alias {} in {} is incomplete",
            pystr::repr_str(raw_name),
            path.display()
        )));
    };
    Ok(AliasEntry {
        class_name,
        device_name,
        parameter_index,
        parameter_name,
    })
}

pub fn save_alias_to(
    path: &Path,
    alias: &str,
    entry: AliasEntry,
    force: bool,
) -> Result<AliasEntry, DeviceProfileError> {
    let name = pystr::strip(alias);
    if name.is_empty() {
        return Err(DeviceProfileError("alias must not be empty".to_string()));
    }
    let mut aliases = load_aliases_from(path)?;
    if let Some(existing) = aliases.get(name)
        && !force
    {
        let same_target = existing.device_name == entry.device_name
            && existing.class_name == entry.class_name
            && existing.parameter_name == entry.parameter_name;
        if !same_target {
            return Err(DeviceProfileError(format!(
                "alias {} is already bound to {} / {}; pass --force to replace it",
                pystr::repr_str(name),
                pystr::repr_str(&existing.device_name),
                pystr::repr_str(&existing.parameter_name),
            )));
        }
    }
    aliases.insert(name.to_string(), entry.clone());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| DeviceProfileError(format!("failed to create directory: {e}")))?;
    }
    let mut aliases_map = Map::new();
    for (k, v) in &aliases {
        aliases_map.insert(k.clone(), v.to_sorted_json());
    }
    let wrapper = json!({ "aliases": Value::Object(aliases_map) });
    let mut payload = serde_json::to_string_pretty(&wrapper)
        .map_err(|e| DeviceProfileError(format!("failed to serialize aliases: {e}")))?;
    payload.push('\n');
    let temp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("device_profiles.json")
    ));
    fs::write(&temp, payload)
        .map_err(|e| DeviceProfileError(format!("failed to write temp profile: {e}")))?;
    fs::rename(&temp, path)
        .map_err(|e| DeviceProfileError(format!("failed to replace profile: {e}")))?;
    Ok(entry)
}

pub fn resolve_alias_from(path: &Path, alias: &str) -> Result<AliasEntry, DeviceProfileError> {
    let aliases = load_aliases_from(path)?;
    aliases.get(alias).cloned().ok_or_else(|| {
        DeviceProfileError(format!(
            "unknown alias {}; run 'device learn --name {alias}' first",
            pystr::repr_str(alias)
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_profile() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-dp-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir.join("device_profiles.json")
    }

    #[test]
    fn save_load_and_resolve_roundtrip() {
        let path = temp_profile();
        let entry = AliasEntry {
            device_name: "Auto Filter".to_string(),
            class_name: "AutoFilter".to_string(),
            parameter_name: "Frequency".to_string(),
            parameter_index: 5,
        };
        save_alias_to(&path, " cutoff ", entry.clone(), false).unwrap();
        assert_eq!(resolve_alias_from(&path, "cutoff").unwrap(), entry);
        let conflict = AliasEntry {
            parameter_name: "Resonance".to_string(),
            ..entry.clone()
        };
        assert!(save_alias_to(&path, "cutoff", conflict.clone(), false).is_err());
        save_alias_to(&path, "cutoff", conflict.clone(), true).unwrap();
        assert_eq!(resolve_alias_from(&path, "cutoff").unwrap(), conflict);
        assert!(resolve_alias_from(&path, "missing").is_err());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
