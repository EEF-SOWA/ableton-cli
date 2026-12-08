//! Read-only inspection of Ableton Live's scanned plugin SQLite database (`liveset/plugins_db.py`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;
use crate::remote::py_truthy;

const SQLITE3_BIN: &str = "/usr/bin/sqlite3";

const QUERY_SQL: &str = "
SELECT p.plugin_id, p.name, p.vendor, p.version, p.dev_identifier,
       p.scanstate, p.enabled, p.subcategories, pm.path
FROM plugins AS p
LEFT JOIN plugin_modules AS pm ON p.module_id = pm.module_id
ORDER BY p.name COLLATE NOCASE, p.plugin_id
";

fn home_dir() -> Result<PathBuf, Stop> {
    if cfg!(windows) {
        return Err(Stop::Fallback);
    }
    let home = std::env::var_os("HOME")
        .and_then(|v| v.into_string().ok())
        .filter(|s| !s.is_empty())
        .ok_or(Stop::Fallback)?;
    Ok(PathBuf::from(pystr::path_str(&home)))
}

fn default_db_candidates() -> Result<Vec<PathBuf>, Stop> {
    let base = home_dir()?
        .join("Library")
        .join("Application Support")
        .join("Ableton")
        .join("Live Database");
    if !base.is_dir() {
        return Ok(Vec::new());
    }
    let Ok(entries) = fs::read_dir(&base) else {
        return Ok(Vec::new());
    };
    let mut matches: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.starts_with("Live-plugins-") && name.ends_with(".db"))
        })
        .collect();
    matches.sort();
    Ok(matches)
}

pub fn resolve_plugin_db_path(db_raw: Option<&str>) -> Result<String, Stop> {
    if let Some(raw) = db_raw {
        let path_str = pystr::path_str(raw);
        let path = Path::new(&path_str);
        if !path.is_file() {
            return Err(AppError::invalid_argument(
                format!("Plugin database not found: {path_str}"),
                "Pass a valid Live-plugins-*.db path via --db.",
            )
            .into());
        }
        return Ok(path_str);
    }
    let candidates = default_db_candidates()?;
    let Some(latest) = candidates.into_iter().last() else {
        return Err(AppError::invalid_argument(
            "Could not locate Live-plugins-*.db in Ableton Live Database directory",
            "Open Ableton Live once to scan plug-ins, or pass --db <path>.",
        )
        .into());
    };
    latest
        .into_os_string()
        .into_string()
        .map_err(|_| Stop::Fallback)
}

fn plugin_format(dev_identifier: &str) -> &'static str {
    let lowered = dev_identifier.to_ascii_lowercase();
    if lowered.starts_with("device:vst3:") {
        "vst3"
    } else if lowered.starts_with("device:vst:") {
        "vst2"
    } else if lowered.starts_with("device:au:") || lowered.starts_with("device:audiounit:") {
        "au"
    } else {
        "other"
    }
}

fn value_as_haystack_str(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(other) => other.to_string(),
    }
}

pub fn list_scanned_plugins(
    db_raw: Option<&str>,
    fmt: &str,
    query: Option<&str>,
    include_disabled: bool,
) -> Result<Map<String, Value>, Stop> {
    if !fmt.is_ascii() {
        return Err(Stop::Fallback);
    }
    let normalized_fmt = pystr::strip(fmt).to_ascii_lowercase();
    if !matches!(normalized_fmt.as_str(), "all" | "vst2" | "vst3" | "au") {
        let shown = pystr::repr_ascii(fmt).ok_or(Stop::Fallback)?;
        return Err(AppError::invalid_argument(
            format!("Unsupported plug-in format {shown}"),
            "Use one of: all, vst2, vst3, au.",
        )
        .into());
    }

    let resolved = resolve_plugin_db_path(db_raw)?;
    let needle = match query {
        Some(q) => {
            if !q.is_ascii() {
                return Err(Stop::Fallback);
            }
            let stripped = pystr::strip(q);
            if stripped.is_empty() {
                None
            } else {
                Some(stripped.to_ascii_lowercase())
            }
        }
        None => None,
    };

    let output = Command::new(SQLITE3_BIN)
        .args(["-readonly", "-json", &resolved, QUERY_SQL])
        .output()
        .map_err(|_| Stop::Fallback)?;
    if !output.status.success() {
        return Err(Stop::Fallback);
    }
    let stdout = String::from_utf8(output.stdout).map_err(|_| Stop::Fallback)?;
    let rows: Vec<Map<String, Value>> = if stdout.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&stdout).map_err(|_| Stop::Fallback)?
    };

    let mut items = Vec::new();
    for row in rows {
        let enabled_val = row.get("enabled").unwrap_or(&Value::Null);
        let enabled_flag = py_truthy(enabled_val);
        if !include_disabled && !enabled_flag {
            continue;
        }
        let dev_id = row
            .get("dev_identifier")
            .and_then(Value::as_str)
            .unwrap_or("");
        let plugin_fmt = plugin_format(dev_id);
        if normalized_fmt != "all" && plugin_fmt != normalized_fmt {
            continue;
        }
        if let Some(needle) = &needle {
            let name = value_as_haystack_str(row.get("name"));
            let vendor = value_as_haystack_str(row.get("vendor"));
            let mod_path = value_as_haystack_str(row.get("path"));
            let subcats = value_as_haystack_str(row.get("subcategories"));
            let haystack = format!("{name} {vendor} {mod_path} {subcats}").to_ascii_lowercase();
            if !haystack.contains(needle) {
                continue;
            }
        }
        let get_or_null = |k: &str| row.get(k).cloned().unwrap_or(Value::Null);
        items.push(json!({
            "plugin_id": get_or_null("plugin_id"),
            "name": get_or_null("name"),
            "vendor": get_or_null("vendor"),
            "version": get_or_null("version"),
            "format": plugin_fmt,
            "dev_identifier": get_or_null("dev_identifier"),
            "path": get_or_null("path"),
            "enabled": enabled_flag,
            "scanstate": get_or_null("scanstate"),
            "subcategories": get_or_null("subcategories"),
        }));
    }

    Ok(output::object(json!({
        "db_path": resolved,
        "count": items.len(),
        "plugins": items,
    })))
}
