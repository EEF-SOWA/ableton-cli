//! Remix project manifest management (`remix_project.json`), as in `src/ableton_cli/remix/manifest.py`.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::ser::{Formatter, PrettyFormatter};
use serde_json::{Map, Serializer, Value, json};

use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;

pub const MANIFEST_FILENAME: &str = "remix_project.json";
pub const SCHEMA_VERSION: i64 = 2;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn remix_error(message: impl Into<String>, hint: impl Into<String>) -> AppError {
    let hint_text: String = hint.into();
    AppError::invalid_argument(message, &hint_text)
}

/// Expands leading `~` or `~/` using `$HOME`, falling back to Python for `~user` or missing `$HOME`.
pub fn expanduser(raw: &str) -> Result<String, Stop> {
    if raw == "~" || raw.starts_with("~/") {
        let home = std::env::var_os("HOME")
            .and_then(|v| v.into_string().ok())
            .filter(|s| !s.is_empty())
            .ok_or(Stop::Fallback)?;
        let home_clean = pystr::path_str(&home);
        if raw == "~" {
            return Ok(home_clean);
        }
        let rest = raw.strip_prefix("~/").unwrap_or("");
        if rest.is_empty() {
            return Ok(home_clean);
        }
        return Ok(pystr::path_str(&format!("{home_clean}/{rest}")));
    }
    if raw.starts_with('~') {
        return Err(Stop::Fallback);
    }
    Ok(pystr::path_str(raw))
}

/// Checks POSIX `Path(text).is_absolute()`.
pub fn is_absolute_posix(path_str: &str) -> bool {
    path_str.starts_with('/')
}

/// Computes `Path(path_str).suffix` on POSIX.
pub fn posix_suffix(path_str: &str) -> &str {
    let name = Path::new(path_str)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    match name.rfind('.') {
        Some(idx) if idx > 0 => &name[idx..],
        _ => "",
    }
}

/// Computes `Path(path_str).stem` on POSIX.
pub fn posix_stem(path_str: &str) -> &str {
    let name = Path::new(path_str)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    match name.rfind('.') {
        Some(idx) if idx > 0 => &name[..idx],
        _ => name,
    }
}

/// Resolves symlinks for the existing prefix and normalizes remaining components, matching
/// Python's `Path(path).resolve(strict=False)`.
pub fn resolve_path_strict_false(path_str: &str) -> Result<String, Stop> {
    let abs_input = if is_absolute_posix(path_str) {
        PathBuf::from(path_str)
    } else {
        std::env::current_dir()
            .map_err(|_| Stop::Fallback)?
            .join(path_str)
    };

    let mut resolved = PathBuf::from("/");
    let mut non_existent_tail = false;

    for comp in abs_input.components() {
        match comp {
            Component::RootDir => {
                resolved = PathBuf::from("/");
            }
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if !non_existent_tail {
                    match fs::canonicalize(&resolved) {
                        Ok(canon) => resolved = canon,
                        Err(_) => {
                            if fs::symlink_metadata(&resolved).is_ok() {
                                // Broken symlink or special permissions: let Python resolve it identically.
                                return Err(Stop::Fallback);
                            }
                            non_existent_tail = true;
                        }
                    }
                }
            }
            Component::Prefix(_) => return Err(Stop::Fallback),
        }
    }

    let s = resolved.to_str().ok_or(Stop::Fallback)?;
    Ok(pystr::path_str(s))
}

pub fn resolve_manifest_path(project: &str) -> Result<String, Stop> {
    let expanded = expanduser(project)?;
    if posix_suffix(&expanded) == ".json" {
        Ok(expanded)
    } else if expanded == "." {
        Ok(MANIFEST_FILENAME.to_string())
    } else if expanded == "/" {
        Ok(format!("/{MANIFEST_FILENAME}"))
    } else {
        Ok(pystr::path_str(&format!("{expanded}/{MANIFEST_FILENAME}")))
    }
}

pub fn default_mastering_targets() -> Map<String, Value> {
    output::object(json!({
        "profile": "anime-club-demo",
        "integrated_lufs": null,
        "true_peak_dbtp_max": -1.0,
        "lra_lu_min": null,
        "lra_lu_max": null,
        "crest_db_min": 6.0,
        "spectrum_profile": "anime-club-balanced",
        "notes": "",
    }))
}

fn default_manifest(source_audio_path: &str, rights_status: &str) -> Map<String, Value> {
    output::object(json!({
        "schema_version": SCHEMA_VERSION,
        "source_audio_path": source_audio_path,
        "rights_status": rights_status,
        "detected_bpm": null,
        "target_bpm": null,
        "detected_key": null,
        "target_key": null,
        "time_signature": "4/4",
        "sections": [],
        "assets": [],
        "stems": [],
        "arrangement_plan": null,
        "ableton_track_refs": {},
        "generated_assets": [],
        "mastering_targets": Value::Object(default_mastering_targets()),
        "reference_tracks": [],
        "analysis_reports": [],
        "master_chain_plan": null,
    }))
}

fn ensure_v2_fields(payload: &mut Map<String, Value>) {
    payload
        .entry("mastering_targets".to_string())
        .or_insert_with(|| Value::Object(default_mastering_targets()));
    payload
        .entry("reference_tracks".to_string())
        .or_insert_with(|| json!([]));
    payload
        .entry("analysis_reports".to_string())
        .or_insert_with(|| json!([]));
    payload
        .entry("master_chain_plan".to_string())
        .or_insert(Value::Null);
}

fn format_version_repr(val: Option<&Value>) -> Result<String, Stop> {
    match val {
        None | Some(Value::Null) => Ok("None".to_string()),
        Some(Value::Bool(true)) => Ok("True".to_string()),
        Some(Value::Bool(false)) => Ok("False".to_string()),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(i.to_string())
            } else if let Some(u) = n.as_u64() {
                Ok(u.to_string())
            } else if let Some(f) = n.as_f64() {
                Ok(pystr::format_py_float(f))
            } else {
                Err(Stop::Fallback)
            }
        }
        Some(Value::String(s)) => Ok(pystr::repr_str(s)),
        _ => Err(Stop::Fallback),
    }
}

fn migrate_manifest(payload: &Map<String, Value>) -> Result<Map<String, Value>, Stop> {
    let version = payload.get("schema_version");
    if version.and_then(Value::as_i64) == Some(SCHEMA_VERSION) && version.is_some_and(Value::is_i64)
    {
        let mut out = payload.clone();
        ensure_v2_fields(&mut out);
        return Ok(out);
    }
    if version.and_then(Value::as_i64) == Some(1) && version.is_some_and(Value::is_i64) {
        let mut out = payload.clone();
        out.insert("schema_version".to_string(), json!(SCHEMA_VERSION));
        ensure_v2_fields(&mut out);
        return Ok(out);
    }
    let repr = format_version_repr(version)?;
    Err(remix_error(
        format!("unsupported remix schema_version: {repr}"),
        format!("Use schema_version {SCHEMA_VERSION}."),
    )
    .into())
}

/// Recursively sorts all JSON object keys alphabetically (`sort_keys=True`).
pub fn sort_json_keys(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted: BTreeMap<&str, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.as_str(), sort_json_keys(v));
            }
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k.to_string(), v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sort_json_keys).collect()),
        other => other.clone(),
    }
}

struct SpacedFormatter;

impl Formatter for SpacedFormatter {
    fn begin_array_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_key<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_value<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        writer.write_all(b": ")
    }
}

fn escape_non_ascii(raw: &str) -> String {
    if raw.is_ascii() {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            use std::fmt::Write;
            let code = c as u32;
            if code <= 0xffff {
                let _ = write!(&mut out, "\\u{code:04x}");
            } else {
                let u = code - 0x10000;
                let hi = 0xd800 + (u >> 10);
                let lo = 0xdc00 + (u & 0x3ff);
                let _ = write!(&mut out, "\\u{hi:04x}\\u{lo:04x}");
            }
        }
    }
    out
}

/// `json.dumps(value, sort_keys=True)` (`ensure_ascii=True`, `", "` / `": "`).
pub fn dumps_sorted_ascii(value: &Value) -> String {
    let sorted = sort_json_keys(value);
    let mut buffer = Vec::new();
    let mut serializer = Serializer::with_formatter(&mut buffer, SpacedFormatter);
    sorted.serialize(&mut serializer).unwrap();
    let raw = String::from_utf8(buffer).unwrap();
    escape_non_ascii(&raw)
}

/// `json.dumps(value, indent=2, sort_keys=True)` (`ensure_ascii=True`).
pub fn dumps_indented_sorted_ascii(value: &Value) -> String {
    let sorted = sort_json_keys(value);
    let mut buffer = Vec::new();
    let mut serializer =
        Serializer::with_formatter(&mut buffer, PrettyFormatter::with_indent(b"  "));
    sorted.serialize(&mut serializer).unwrap();
    let raw = String::from_utf8(buffer).unwrap();
    escape_non_ascii(&raw)
}

fn create_temp_sibling(target: &Path) -> Result<(fs::File, PathBuf), std::io::Error> {
    let parent = target.parent().unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(MANIFEST_FILENAME);
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{name}.{pid}.{seq}.tmp"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => return Ok((file, tmp_path)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate unique temp file",
    ))
}

/// Write the manifest atomically: a temporary sibling is flushed and renamed over the target.
pub fn save_manifest(project: &str, manifest: &Map<String, Value>) -> Result<String, Stop> {
    let manifest_path_str = resolve_manifest_path(project)?;
    let target_str = resolve_path_strict_false(&manifest_path_str)?;
    let target = Path::new(&target_str);
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|_| Stop::Fallback)?;
    }
    let content = format!(
        "{}\n",
        dumps_indented_sorted_ascii(&Value::Object(manifest.clone()))
    );
    let (mut file, tmp_path) = create_temp_sibling(target).map_err(|_| Stop::Fallback)?;
    let write_result = file
        .write_all(content.as_bytes())
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all());
    drop(file);
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err(Stop::Fallback);
    }
    if target.exists()
        && let Ok(metadata) = fs::metadata(target)
        && fs::set_permissions(&tmp_path, metadata.permissions()).is_err()
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(Stop::Fallback);
    }
    if fs::rename(&tmp_path, target).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Err(Stop::Fallback);
    }
    Ok(manifest_path_str)
}

pub fn load_manifest(project: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path_str = resolve_manifest_path(project)?;
    let manifest_path = Path::new(&manifest_path_str);
    if !manifest_path.exists() {
        return Err(remix_error(
            format!("remix manifest not found: {manifest_path_str}"),
            "Run 'ableton-cli remix init' first or pass the manifest JSON path.",
        )
        .into());
    }
    let raw = fs::read_to_string(manifest_path).map_err(|_| Stop::Fallback)?;
    let value: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => {
            if raw.contains("NaN") || raw.contains("Infinity") {
                return Err(Stop::Fallback);
            }
            return Err(remix_error(
                format!("remix manifest is not valid JSON: {manifest_path_str}"),
                "Fix remix_project.json before retrying.",
            )
            .into());
        }
    };
    let Some(obj) = value.as_object() else {
        return Err(remix_error(
            "remix manifest root must be an object",
            "Use a remix_project.json object generated by 'remix init'.",
        )
        .into());
    };
    // Migrated in memory only: reading must not write; the next command that saves persists it.
    migrate_manifest(obj)
}

pub fn init_manifest(
    source_audio_path: &str,
    project: &str,
    rights_status: &str,
) -> Result<String, Stop> {
    let source = expanduser(source_audio_path)?;
    if !is_absolute_posix(&source) {
        return Err(remix_error(
            format!(
                "source_audio_path must be absolute, got {}",
                pystr::repr_str(&source)
            ),
            "Pass an absolute path to --source.",
        )
        .into());
    }
    let manifest_path_str = resolve_manifest_path(project)?;
    let manifest_path = Path::new(&manifest_path_str);
    if manifest_path.exists() {
        return Err(remix_error(
            format!("remix manifest already exists: {manifest_path_str}"),
            "Pass a new --project path, or keep working in this project.",
        )
        .into());
    }
    let resolved_source = resolve_path_strict_false(&source)?;
    let manifest = default_manifest(&resolved_source, pystr::strip(rights_status));
    save_manifest(&manifest_path_str, &manifest)?;
    Ok(manifest_path_str)
}

pub fn inspect_manifest(project: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path_str = resolve_manifest_path(project)?;
    let manifest = load_manifest(&manifest_path_str)?;
    let empty_arr = Vec::new();
    let assets_len = manifest
        .get("assets")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr)
        .len();
    let stems_len = manifest
        .get("stems")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr)
        .len();
    let sections_len = manifest
        .get("sections")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr)
        .len();
    let refs_len = manifest
        .get("reference_tracks")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr)
        .len();
    let reports_len = manifest
        .get("analysis_reports")
        .and_then(Value::as_array)
        .unwrap_or(&empty_arr)
        .len();

    Ok(output::object(json!({
        "project": manifest_path_str,
        "schema_version": manifest.get("schema_version").cloned().unwrap_or(Value::Null),
        "source_audio_path": manifest.get("source_audio_path").cloned().unwrap_or(Value::Null),
        "rights_status": manifest.get("rights_status").cloned().unwrap_or_else(|| json!("unspecified")),
        "asset_count": assets_len,
        "stem_count": stems_len,
        "section_count": sections_len,
        "has_arrangement_plan": manifest.get("arrangement_plan").is_some_and(|v| !v.is_null()),
        "target_bpm": manifest.get("target_bpm").cloned().unwrap_or(Value::Null),
        "target_key": manifest.get("target_key").cloned().unwrap_or(Value::Null),
        "mastering_targets": manifest.get("mastering_targets").cloned().unwrap_or(Value::Null),
        "reference_track_count": refs_len,
        "analysis_report_count": reports_len,
        "has_master_chain_plan": manifest.get("master_chain_plan").is_some_and(|v| !v.is_null()),
    })))
}

pub fn set_target(
    project: &str,
    bpm: Option<f64>,
    key: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let manifest_path_str = resolve_manifest_path(project)?;
    let mut manifest = load_manifest(&manifest_path_str)?;
    if let Some(b) = bpm {
        if !b.is_finite() {
            return Err(Stop::Fallback);
        }
        if b <= 0.0 {
            return Err(remix_error(
                format!("bpm must be > 0, got {}", pystr::format_py_float(b)),
                "Pass a positive --bpm value.",
            )
            .into());
        }
        manifest.insert("target_bpm".to_string(), json!(b));
    }
    if let Some(k) = key {
        let parsed_key = pystr::strip(k);
        if parsed_key.is_empty() {
            return Err(remix_error("key must not be empty", "Pass a non-empty --key.").into());
        }
        manifest.insert("target_key".to_string(), json!(parsed_key));
    }
    save_manifest(&manifest_path_str, &manifest)?;
    Ok(output::object(json!({
        "project": manifest_path_str,
        "target_bpm": manifest.get("target_bpm").cloned().unwrap_or(Value::Null),
        "target_key": manifest.get("target_key").cloned().unwrap_or(Value::Null),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-remix-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn init_migrate_v1_and_inspect_roundtrip() {
        let dir = temp_dir("manifest");
        let source = dir.join("song.wav");
        fs::write(&source, b"audio").unwrap();

        let proj_dir = dir.join("proj");
        let manifest_path = init_manifest(
            source.to_str().unwrap(),
            proj_dir.to_str().unwrap(),
            "private_test",
        )
        .ok()
        .unwrap();
        let inspected = inspect_manifest(&manifest_path).ok().unwrap();
        assert_eq!(inspected["schema_version"], 2);
        assert_eq!(inspected["rights_status"], "private_test");

        // Downgrade to v1 and strip v2 field, verify in-memory migration does not write.
        let mut raw: Map<String, Value> =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        raw.insert("schema_version".to_string(), json!(1));
        raw.remove("mastering_targets");
        let v1_text = serde_json::to_string_pretty(&raw).unwrap();
        fs::write(&manifest_path, &v1_text).unwrap();

        let migrated = load_manifest(&manifest_path).ok().unwrap();
        assert_eq!(migrated["schema_version"], 2);
        assert_eq!(migrated["mastering_targets"]["profile"], "anime-club-demo");
        assert_eq!(fs::read_to_string(&manifest_path).unwrap(), v1_text);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_refuses_to_overwrite_an_existing_manifest() {
        let dir = temp_dir("no-overwrite");
        let source = dir.join("song.wav");
        fs::write(&source, b"audio").unwrap();
        let project = dir.join("proj");
        let manifest_path = init_manifest(
            source.to_str().unwrap(),
            project.to_str().unwrap(),
            "unspecified",
        )
        .ok()
        .unwrap();
        let before = fs::read(&manifest_path).unwrap();

        let err = init_manifest(
            source.to_str().unwrap(),
            project.to_str().unwrap(),
            "private_test",
        )
        .expect_err("expected existing manifest refusal");
        let Stop::Error(err) = err else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert!(err.message.contains("already exists"));
        assert_eq!(fs::read(&manifest_path).unwrap(), before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_manifest_writes_atomically_and_cleans_up_the_temp_file() {
        let dir = temp_dir("atomic");
        let source = dir.join("song.wav");
        fs::write(&source, b"audio").unwrap();
        let project = dir.join("proj");
        let manifest_path = init_manifest(
            source.to_str().unwrap(),
            project.to_str().unwrap(),
            "unspecified",
        )
        .ok()
        .unwrap();

        let mut updated = load_manifest(&manifest_path).ok().unwrap();
        updated.insert("target_bpm".to_string(), json!(128.0));
        save_manifest(&manifest_path, &updated).ok().unwrap();
        assert_eq!(
            load_manifest(&manifest_path).ok().unwrap()["target_bpm"],
            128.0
        );
        let entries: Vec<String> = fs::read_dir(dir.join("proj"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![MANIFEST_FILENAME.to_string()]);

        // A failed rename removes its temporary file and leaves the existing manifest intact.
        let before = fs::read(&manifest_path).unwrap();
        let dir_target = dir.join("as_dir.json");
        fs::create_dir(&dir_target).unwrap();
        fs::write(dir_target.join("keep"), b"x").unwrap();
        assert!(save_manifest(dir_target.to_str().unwrap(), &updated).is_err());
        assert_eq!(fs::read(&manifest_path).unwrap(), before);
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_helpers_match_posix_conventions() {
        assert_eq!(posix_suffix("a/b/proj.json"), ".json");
        assert_eq!(posix_suffix("a/b/.json"), "");
        assert_eq!(posix_stem("/tmp/render.wav"), "render");
        assert_eq!(
            resolve_manifest_path("./proj").ok().unwrap(),
            "proj/remix_project.json"
        );
        assert_eq!(
            resolve_manifest_path("proj/custom.json").ok().unwrap(),
            "proj/custom.json"
        );
    }
}
