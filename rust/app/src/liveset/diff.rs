//! Offline `set diff`, matching `liveset/diff.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;
use crate::session_cmds::compute_session_diff;

use super::document::LiveSetDocument;
use super::inspect::inspect_live_set;

fn index_by_key(items: &[Value], key: &str) -> Map<String, Value> {
    let mut map = Map::new();
    for item in items {
        let Some(k) = item.get(key) else {
            continue;
        };
        let key_str = match k {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        map.insert(key_str, item.clone());
    }
    map
}

fn diffable(document: &LiveSetDocument) -> Result<Map<String, Value>, Stop> {
    let summary = inspect_live_set(document)?;
    let tracks = summary
        .get("tracks")
        .and_then(Value::as_array)
        .map(|a| index_by_key(a, "id"))
        .unwrap_or_default();
    let return_tracks = summary
        .get("return_tracks")
        .and_then(Value::as_array)
        .map(|a| index_by_key(a, "id"))
        .unwrap_or_default();
    let scenes = summary
        .get("scenes")
        .and_then(Value::as_array)
        .map(|a| index_by_key(a, "index"))
        .unwrap_or_default();
    let locators = summary
        .get("locators")
        .and_then(Value::as_array)
        .map(|a| index_by_key(a, "id"))
        .unwrap_or_default();

    let mut plugins = Map::new();
    if let Some(items) = summary.get("plugins").and_then(Value::as_array) {
        for item in items {
            let fmt = item.get("format").and_then(Value::as_str).unwrap_or("");
            let name = item.get("name").and_then(Value::as_str).unwrap_or("");
            plugins.insert(format!("{fmt}:{name}"), item.clone());
        }
    }

    Ok(output::object(json!({
        "version": summary.get("version").cloned().unwrap_or(Value::Null),
        "song": summary.get("song").cloned().unwrap_or(Value::Null),
        "tracks": Value::Object(tracks),
        "return_tracks": Value::Object(return_tracks),
        "scenes": Value::Object(scenes),
        "locators": Value::Object(locators),
        "plugins": Value::Object(plugins),
    })))
}

pub fn diff_live_sets(
    before: &LiveSetDocument,
    after: &LiveSetDocument,
) -> Result<Map<String, Value>, Stop> {
    let before_map = diffable(before)?;
    let after_map = diffable(after)?;
    let (added, removed, changed) = compute_session_diff(&before_map, &after_map)?;
    Ok(output::object(json!({
        "from_path": before.path_str,
        "to_path": after.path_str,
        "added": added,
        "removed": removed,
        "changed": changed,
    })))
}
