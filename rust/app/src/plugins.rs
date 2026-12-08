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

/// Validates an empty or absent `plugins.toml` manifest. If the manifest lists managed plugins,
/// returns `Err(Stop::Fallback)` so the Python plugin host inspects them.
pub fn validate_empty_manifest(path_str: &str) -> Result<Result<(), AppError>, Stop> {
    let path = Path::new(path_str);
    if !path.exists() {
        return Ok(Ok(()));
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
        let reprs: Vec<String> = unknown_roots.iter().map(|s| pystr::repr_str(s)).collect();
        return Ok(Err(manifest_invalid(
            path_str,
            &format!("unknown top-level keys [{}]", reprs.join(", ")),
        )));
    }
    match table.get("plugins") {
        None => Ok(Ok(())),
        Some(toml::Value::Table(plugins)) if plugins.is_empty() => Ok(Ok(())),
        Some(toml::Value::Table(_)) => Err(Stop::Fallback),
        Some(_) => Ok(Err(manifest_invalid(path_str, "'plugins' must be a table"))),
    }
}

fn manifest_invalid(path: &str, problem: &str) -> AppError {
    AppError::config_invalid(
        format!("Plugin manifest {path} {problem}"),
        "Restore the file, or delete it and reinstall plugins with 'ableton-cli plugins install'.",
    )
}

pub fn plugin_health(enabled: bool) -> Result<PluginHealth, Stop> {
    let manifest_path = plugin_manifest_path()?;
    match validate_empty_manifest(&manifest_path)? {
        Ok(()) => Ok(PluginHealth {
            enabled,
            loaded: Vec::new(),
            failed: Vec::new(),
            out_of_sync: Vec::new(),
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
