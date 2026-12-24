//! Read-only inspection of Ableton Live's scanned plugin SQLite database (`liveset/plugins_db.py`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::platform_paths::home_dir;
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
    let normalized_fmt = pystr::strip(fmt).to_lowercase();
    if !matches!(normalized_fmt.as_str(), "all" | "vst2" | "vst3" | "au") {
        let shown = pystr::repr_str(fmt);
        return Err(AppError::invalid_argument(
            format!("Unsupported plug-in format {shown}"),
            "Use one of: all, vst2, vst3, au.",
        )
        .into());
    }

    let resolved = resolve_plugin_db_path(db_raw)?;
    let needle = query
        .map(|q| pystr::strip(q).to_lowercase())
        .filter(|q| !q.is_empty());

    let rows = query_rows(&resolved, QUERY_SQL)?;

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
            let haystack = format!("{name} {vendor} {mod_path} {subcats}").to_lowercase();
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

/// The installed module of a VST3 class, from the class ID Live keeps in its plug-in DB.
pub fn vst3_module_path(db_raw: Option<&str>, class_id: &[u8; 16]) -> Result<Option<String>, Stop> {
    let hexed: String = class_id.iter().map(|b| format!("{b:02x}")).collect();
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        &hexed[..8],
        &hexed[8..12],
        &hexed[12..16],
        &hexed[16..20],
        &hexed[20..]
    );
    let resolved = resolve_plugin_db_path(db_raw)?;
    // uuid is hex digits and dashes only, so it is safe to inline into the SQL.
    let sql = format!(
        "SELECT pm.path FROM plugins AS p \
         JOIN plugin_modules AS pm ON p.module_id = pm.module_id \
         WHERE p.dev_identifier LIKE 'device:vst3:%' AND lower(p.dev_identifier) LIKE '%:{uuid}' \
         ORDER BY p.plugin_id DESC LIMIT 1"
    );
    Ok(query_rows(&resolved, &sql)?
        .first()
        .and_then(|row| row.get("path"))
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .map(str::to_string))
}

/// Whether Live scanned a plug-in module at one of `paths`; uses `db_raw` if given, else the
/// newest default DB, and is false when there is none.
pub fn plugin_module_known(db_raw: Option<&str>, paths: &[&str]) -> Result<bool, Stop> {
    let resolved = match db_raw {
        Some(_) => resolve_plugin_db_path(db_raw)?,
        None => match default_db_candidates()?.pop() {
            Some(latest) => latest
                .into_os_string()
                .into_string()
                .map_err(|_| Stop::Fallback)?,
            None => return Ok(false),
        },
    };
    let quoted: Vec<String> = paths
        .iter()
        .map(|path| format!("'{}'", path.replace('\'', "''")))
        .collect();
    let sql = format!(
        "SELECT 1 AS known FROM plugin_modules WHERE path IN ({}) LIMIT 1",
        quoted.join(", ")
    );
    Ok(!query_rows(&resolved, &sql)?.is_empty())
}

/// Runs `sql` read-only through a `file:` URI, which also keeps `-init.db` from parsing as an
/// option. macOS sqlite3 cannot read a WAL DB read-only once Live has quit and removed its
/// `-wal`/`-shm` files; with no `-wal` file every row is in the DB itself, so `immutable=1` reads it.
fn sqlite3(resolved: &str, sql: &str) -> Result<std::process::Output, Stop> {
    // SQLite names the -wal file after the real path, so resolve a symlinked --db first.
    let real = fs::canonicalize(resolved)
        .map_or(resolved.to_string(), |p| p.to_string_lossy().into_owned());
    let escaped = real
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    let wal = Path::new(&format!("{real}-wal")).exists();
    let mode = if wal {
        "mode=ro"
    } else {
        "mode=ro&immutable=1"
    };
    Command::new(SQLITE3_BIN)
        .args(["-json", &format!("file:{escaped}?{mode}"), sql])
        .output()
        .map_err(|_| Stop::Fallback)
}

/// The sqlite3 CLI's error reduced to Python's `str(sqlite3.Error)`.
fn sqlite_cause(stderr: &str) -> &str {
    let line = stderr.trim().lines().last().unwrap_or("");
    let message = line.strip_prefix("Error: ").unwrap_or(line);
    let message = message.strip_prefix("in prepare, ").unwrap_or(message);
    let message = message
        .strip_prefix("unable to open database \"")
        .and_then(|rest| rest.rsplit_once("\": "))
        .map_or(message, |(_, cause)| cause);
    match message.rsplit_once(" (") {
        Some((text, code))
            if code.len() > 1
                && code.ends_with(')')
                && code[..code.len() - 1].bytes().all(|b| b.is_ascii_digit()) =>
        {
            text
        }
        _ => message,
    }
}

fn query_rows(resolved: &str, sql: &str) -> Result<Vec<Map<String, Value>>, Stop> {
    let output = sqlite3(resolved, sql)?;
    if !output.status.success() {
        let name = Path::new(resolved)
            .file_name()
            .map_or(resolved.to_string(), |n| n.to_string_lossy().into_owned());
        let stderr = String::from_utf8_lossy(&output.stderr);
        let cause = sqlite_cause(&stderr);
        return Err(AppError::invalid_argument(
            format!("Invalid Live plugin database {name}: {cause}"),
            "Pass a valid Ableton Live-plugins-*.db SQLite file.",
        )
        .into());
    }
    let stdout = String::from_utf8(output.stdout).map_err(|_| Stop::Fallback)?;
    if stdout.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&stdout).map_err(|_| Stop::Fallback)
}

/// A minimal Live plug-in DB at `dir/name` with `extra_sql` run after the schema.
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn test_db(dir: &Path, name: &str, extra_sql: &str) -> String {
    let path = dir.join(name);
    let _ = fs::remove_file(&path);
    let schema = "CREATE TABLE plugins (plugin_id INTEGER PRIMARY KEY, module_id INTEGER, \
                  dev_identifier TEXT); \
                  CREATE TABLE plugin_modules (module_id INTEGER PRIMARY KEY, path TEXT);";
    let status = Command::new(SQLITE3_BIN)
        .arg(&path)
        .arg(format!("{schema} {extra_sql}"))
        .status()
        .unwrap();
    assert!(status.success());
    path.to_string_lossy().into_owned()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    const SERUM: &str = "INSERT INTO plugin_modules VALUES (1, '/Library/Audio/Plug-Ins/VST3/Serum.vst3'); \
         INSERT INTO plugins VALUES (1, 1, 'device:vst3:instr:56535458-6673-5873-6572-756d00000000');";
    const CLASS_ID: [u8; 16] = *b"VSTXfsXserum\0\0\0\0";

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-plugins-db-{name}-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn vst3_module_path_matches_misses_and_rejects_corrupt_databases() {
        let dir = temp_dir("vst3");
        let db = test_db(&dir, "Live-plugins-1.db", SERUM);
        assert_eq!(
            vst3_module_path(Some(&db), &CLASS_ID)
                .ok()
                .unwrap()
                .as_deref(),
            Some("/Library/Audio/Plug-Ins/VST3/Serum.vst3")
        );
        assert_eq!(vst3_module_path(Some(&db), &[0; 16]).ok().unwrap(), None);

        let corrupt = dir.join("corrupt.db");
        fs::write(&corrupt, b"not a database").unwrap();
        match vst3_module_path(Some(&corrupt.to_string_lossy()), &CLASS_ID) {
            Err(Stop::Error(e)) => {
                assert_eq!(e.code, "INVALID_ARGUMENT");
                assert_eq!(
                    e.message,
                    "Invalid Live plugin database corrupt.db: file is not a database"
                );
            }
            _ => panic!("expected INVALID_ARGUMENT"),
        }
    }

    #[test]
    fn non_ascii_queries_and_formats_do_not_fall_back() {
        let dir = temp_dir("unicode");
        let path = dir.join("Live-plugins-2.db");
        let _ = fs::remove_file(&path);
        let status = Command::new(SQLITE3_BIN)
            .arg(&path)
            .arg(
                "CREATE TABLE plugins (plugin_id INTEGER PRIMARY KEY, module_id INTEGER, \
                 dev_identifier TEXT, name TEXT, vendor TEXT, version TEXT, scanstate INTEGER, \
                 enabled INTEGER, subcategories TEXT); \
                 CREATE TABLE plugin_modules (module_id INTEGER PRIMARY KEY, path TEXT); \
                 INSERT INTO plugins VALUES (1, NULL, 'device:vst3:a', 'ÉCHO 한글', 'V', '1', 1, 1, ''); \
                 INSERT INTO plugins VALUES (2, NULL, 'device:vst3:b', 'Echo', 'V', '1', 1, 1, '');",
            )
            .status()
            .unwrap();
        assert!(status.success());
        let db = path.to_string_lossy().into_owned();
        for query in ["écho", "한글"] {
            let listed = list_scanned_plugins(Some(&db), "all", Some(query), false)
                .ok()
                .unwrap();
            assert_eq!(listed["count"], 1, "{query}");
            assert_eq!(listed["plugins"][0]["plugin_id"], 1);
        }
        assert!(matches!(
            list_scanned_plugins(Some(&db), "é", None, false),
            Err(Stop::Error(e)) if e.message == "Unsupported plug-in format 'é'"
        ));
    }

    #[test]
    fn sqlite_cause_matches_python_sqlite3_errors() {
        for (stderr, python) in [
            (
                "Error: in prepare, no such table: plugin_modules\n",
                "no such table: plugin_modules",
            ),
            (
                "Error: in prepare, file is not a database (26)",
                "file is not a database",
            ),
            (
                "Error: unable to open database \"file:/x.db?mode=ro\": unable to open database file",
                "unable to open database file",
            ),
        ] {
            assert_eq!(sqlite_cause(stderr), python);
        }
    }

    #[test]
    fn a_leading_dash_database_name_is_not_a_sqlite3_option() {
        let dir = temp_dir("dash");
        let db = test_db(&dir, "-init.db", SERUM);
        assert!(
            vst3_module_path(Some(&db), &CLASS_ID)
                .ok()
                .unwrap()
                .is_some()
        );
        // pystr::path_str turns "./-init.db" into "-init.db"; read-only mode never creates it.
        let output = sqlite3("-ableton-cli-missing.db", "SELECT 1").ok().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!stderr.contains("unknown option"), "{stderr}");
        assert!(!Path::new("-ableton-cli-missing.db").exists());
    }

    #[test]
    fn plugin_module_known_checks_every_path() {
        let dir = temp_dir("known");
        let db = test_db(
            &dir,
            "Live-plugins-1.db",
            "INSERT INTO plugin_modules VALUES (1, '/Library/Audio/Plug-Ins/VST/O''Synth.vst');",
        );
        let known = |paths: &[&str]| plugin_module_known(Some(&db), paths).ok().unwrap();
        assert!(known(&[
            "/x.vst",
            "/Library/Audio/Plug-Ins/VST/O'Synth.vst"
        ]));
        assert!(!known(&["/x.vst"]));
    }

    #[test]
    fn opens_a_wal_database_without_its_shm_file() {
        let dir = temp_dir("wal 50%?#");
        let db = test_db(&dir, "Live-plugins-1.db", "PRAGMA journal_mode=WAL;");
        // A clean close removes -wal and -shm, as when Live quits.
        assert!(!Path::new(&format!("{db}-shm")).exists());
        assert!(plugin_module_known(Some(&db), &["/x.vst"]).is_ok());
    }
}
