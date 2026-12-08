//! Stem listing and explicit unsupported split validation, as in `src/ableton_cli/remix/stems.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;

use super::manifest::{
    expanduser, is_absolute_posix, load_manifest, remix_error, resolve_manifest_path,
    resolve_path_strict_false,
};
use super::unsupported::fail_unsupported;

pub fn list_stems(project: &str) -> Result<Map<String, Value>, Stop> {
    let manifest_path = resolve_manifest_path(project)?;
    let manifest = load_manifest(&manifest_path)?;
    let stems = manifest
        .get("stems")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(output::object(json!({
        "project": manifest_path,
        "stem_count": stems.len(),
        "stems": stems,
    })))
}

pub fn split_stems(project: &str, provider: &str, out: &str) -> Result<Map<String, Value>, Stop> {
    if provider != "manual" && provider != "external" {
        return Err(remix_error(
            format!("unknown stem provider: {provider}"),
            "Use provider manual or external.",
        )
        .into());
    }
    let out_path = expanduser(out)?;
    if !is_absolute_posix(&out_path) {
        return Err(remix_error(
            format!("out must be absolute, got '{}'", out_path),
            "Pass an absolute output directory.",
        )
        .into());
    }
    let resolved_manifest = resolve_manifest_path(project)?;
    let resolved_out = resolve_path_strict_false(&out_path)?;
    Err(fail_unsupported(
        "audio stems split",
        &[
            ("project", json!(resolved_manifest)),
            ("provider", json!(provider)),
            ("out", json!(resolved_out)),
        ],
    ))
}
