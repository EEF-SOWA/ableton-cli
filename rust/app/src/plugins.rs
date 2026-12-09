//! Phase 1 plugin status & manifest compatibility (ADR-003),
//! as in `src/ableton_cli/plugins/{host,manifest,status}.py`.

use std::fs;
use std::path::Path;

use crate::config;
use crate::errors::{AppError, Stop};
use crate::pystr;

pub const PLUGIN_API_VERSION: i64 = 1;
const PLUGINS_SWITCH_ENV: &str = "ABLETON_CLI_PLUGINS";
const PLUGIN_MANIFEST_ENV: &str = "ABLETON_CLI_PLUGIN_MANIFEST";
const MANIFEST_FILE_NAME: &str = "plugins.toml";

#[derive(Clone, Debug)]
pub struct PluginHealth {
    pub enabled: bool,
    pub loaded: Vec<String>,
    pub failed: Vec<String>,
    pub out_of_sync: Vec<String>,
    pub manifest_error: Option<String>,
}

pub fn plugins_enabled() -> Result<bool, Stop> {
    let Some(raw) = std::env::var_os(PLUGINS_SWITCH_ENV) else {
        return Ok(true);
    };
    let value = raw.into_string().map_err(|_| Stop::Fallback)?;
    match value.as_str() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(AppError::config_invalid(
            format!(
                "Invalid {PLUGINS_SWITCH_ENV} value: {}",
                pystr::repr_str(&value)
            ),
            &format!("Set {PLUGINS_SWITCH_ENV} to 'on' or 'off', or unset it."),
        )
        .into()),
    }
}

pub fn plugin_manifest_path() -> Result<String, Stop> {
    if let Some(override_path) = std::env::var_os(PLUGIN_MANIFEST_ENV) {
        let text = override_path.into_string().map_err(|_| Stop::Fallback)?;
        if !text.is_empty() {
            return Ok(pystr::path_str(&text));
        }
    }
    let config_file = config::default_config_path()?;
    let parent = Path::new(&config_file)
        .parent()
        .and_then(|p| p.to_str())
        .ok_or(Stop::Fallback)?;
    Ok(pystr::path_str(&format!("{parent}/{MANIFEST_FILE_NAME}")))
}

const REQUIRED_KEYS: [&str; 4] = ["source", "rev", "distribution", "version"];
const OPTIONAL_KEYS: [&str; 1] = ["requested_ref"];

/// A `[plugins.<name>]` entry of `plugins.toml`, as in `manifest.py`.
#[derive(Clone, Debug)]
pub struct ManifestEntry {
    pub name: String,
    pub source: String,
    pub requested_ref: Option<String>,
    pub rev: String,
}

/// Reads and validates `plugins.toml` like `read_manifest`; entries are sorted by name.
pub fn read_manifest(path_str: &str) -> Result<Result<Vec<ManifestEntry>, AppError>, Stop> {
    let path = Path::new(path_str);
    if !path.exists() {
        return Ok(Ok(Vec::new()));
    }
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            return Ok(Err(manifest_invalid(
                path_str,
                &format!("cannot be read: {e}"),
            )));
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(_) => return Err(Stop::Fallback),
    };
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            return Ok(Err(manifest_invalid(
                path_str,
                &format!("cannot be read: {e}"),
            )));
        }
    };
    let mut unknown_roots: Vec<String> = table
        .keys()
        .filter(|k| k.as_str() != "plugins")
        .cloned()
        .collect();
    unknown_roots.sort();
    if !unknown_roots.is_empty() {
        let roots: Vec<&str> = unknown_roots.iter().map(String::as_str).collect();
        return Ok(Err(manifest_invalid(
            path_str,
            &format!("unknown top-level keys {}", py_str_list(&roots)),
        )));
    }
    let plugins = match table.get("plugins") {
        None => return Ok(Ok(Vec::new())),
        Some(toml::Value::Table(plugins)) => plugins,
        Some(_) => return Ok(Err(manifest_invalid(path_str, "'plugins' must be a table"))),
    };
    let mut names: Vec<&String> = plugins.keys().collect();
    names.sort();
    let mut entries = Vec::with_capacity(names.len());
    for name in names {
        match manifest_entry(path_str, name, &plugins[name.as_str()]) {
            Ok(entry) => entries.push(entry),
            Err(err) => return Ok(Err(err)),
        }
    }
    Ok(Ok(entries))
}

fn manifest_entry(path: &str, name: &str, value: &toml::Value) -> Result<ManifestEntry, AppError> {
    let toml::Value::Table(table) = value else {
        return Err(manifest_invalid(
            path,
            &format!("[plugins.{name}] must be a table"),
        ));
    };
    let mut unknown: Vec<&str> = table
        .keys()
        .map(String::as_str)
        .filter(|key| !REQUIRED_KEYS.contains(key) && !OPTIONAL_KEYS.contains(key))
        .collect();
    unknown.sort();
    let missing: Vec<&str> = REQUIRED_KEYS
        .into_iter()
        .filter(|key| !table.contains_key(*key))
        .collect();
    if !unknown.is_empty() || !missing.is_empty() {
        return Err(manifest_invalid(
            path,
            &format!(
                "[plugins.{name}] has unknown keys {}, missing {}",
                py_str_list(&unknown),
                py_str_list(&missing)
            ),
        ));
    }
    let mut values = Vec::new();
    for key in REQUIRED_KEYS.into_iter().chain(OPTIONAL_KEYS) {
        match table.get(key) {
            None => values.push(None),
            Some(toml::Value::String(text)) => values.push(Some(text.clone())),
            Some(_) => {
                return Err(manifest_invalid(
                    path,
                    &format!("[plugins.{name}].{key} must be a string"),
                ));
            }
        }
    }
    // Required keys were checked above, so only requested_ref can be None.
    let rev = values[1].clone().unwrap_or_default();
    if rev.len() != 40 || !rev.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(manifest_invalid(
            path,
            &format!("[plugins.{name}].rev must be a full 40-character commit SHA"),
        ));
    }
    Ok(ManifestEntry {
        name: name.to_string(),
        source: values[0].clone().unwrap_or_default(),
        requested_ref: values[4].clone(),
        rev,
    })
}

/// Python's `repr()` of a list of strings.
fn py_str_list(items: &[&str]) -> String {
    let reprs: Vec<String> = items.iter().map(|item| pystr::repr_str(item)).collect();
    format!("[{}]", reprs.join(", "))
}

/// A managed entry as `plugin_listing` reports it.
// shortcut: the Rust binary hosts no Python plugins, so nothing is ever installed for it;
// installed_rev/in_sync change once Rust gets plugin support.
pub fn listing_entry(enabled: bool, entry: &ManifestEntry) -> serde_json::Value {
    serde_json::json!({
        "name": entry.name,
        "state": if enabled { "not_installed" } else { "disabled" },
        "description": null,
        "distribution": null,
        "commands": [],
        "skills": [],
        "error": null,
        "managed": true,
        "source": {
            "url": entry.source,
            "requested_ref": entry.requested_ref,
            "rev": entry.rev,
        },
        "installed_rev": null,
        "in_sync": false,
    })
}

fn manifest_invalid(path: &str, problem: &str) -> AppError {
    AppError::config_invalid(
        format!("Plugin manifest {path} {problem}"),
        "Restore the file, or delete it and reinstall plugins with 'ableton-cli plugins install'.",
    )
}

pub fn plugin_health(enabled: bool) -> Result<PluginHealth, Stop> {
    let manifest_path = plugin_manifest_path()?;
    match read_manifest(&manifest_path)? {
        Ok(entries) => Ok(PluginHealth {
            enabled,
            loaded: Vec::new(),
            failed: Vec::new(),
            out_of_sync: entries.into_iter().map(|entry| entry.name).collect(),
            manifest_error: None,
        }),
        Err(err) => Ok(PluginHealth {
            enabled,
            loaded: Vec::new(),
            failed: Vec::new(),
            out_of_sync: Vec::new(),
            manifest_error: Some(err.message),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(text: &str) -> Result<Vec<ManifestEntry>, AppError> {
        let path = std::env::temp_dir().join(format!(
            "ableton-cli-plugins-{}-{}.toml",
            std::process::id(),
            text.len()
        ));
        fs::write(&path, text).unwrap();
        let read = read_manifest(&path.to_string_lossy()).ok().unwrap();
        fs::remove_file(&path).unwrap();
        read
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn managed_entries_are_read_sorted_by_name() {
        let text = format!(
            "[plugins.zeta]\nsource = \"https://github.com/a/z\"\nrev = \"{SHA}\"\ndistribution = \"z\"\nversion = \"1\"\n\
             [plugins.alpha]\nsource = \"https://github.com/a/a\"\nrev = \"{SHA}\"\ndistribution = \"a\"\nversion = \"1\"\nrequested_ref = \"main\"\n"
        );
        let entries = manifest(&text).ok().unwrap();
        assert_eq!(entries[0].name, "alpha");
        assert_eq!(entries[0].requested_ref.as_deref(), Some("main"));
        assert_eq!(entries[1].name, "zeta");
        let listed = listing_entry(true, &entries[1]);
        assert_eq!(listed["state"], "not_installed");
        assert_eq!(listed["in_sync"], false);
        assert_eq!(listing_entry(false, &entries[1])["state"], "disabled");
    }

    #[test]
    fn invalid_entries_get_the_python_messages() {
        let err = manifest("[plugins.x]\nsource = \"s\"\nextra = 1\n")
            .err()
            .unwrap();
        assert!(err.message.ends_with(
            "[plugins.x] has unknown keys ['extra'], missing ['rev', 'distribution', 'version']"
        ));
        let text =
            "[plugins.x]\nsource = \"s\"\nrev = \"abc\"\ndistribution = \"d\"\nversion = \"1\"\n";
        let err = manifest(text).err().unwrap();
        assert!(
            err.message
                .ends_with("[plugins.x].rev must be a full 40-character commit SHA")
        );
        let err = manifest("plugins = 1\n").err().unwrap();
        assert!(err.message.ends_with("'plugins' must be a table"));
    }
}
