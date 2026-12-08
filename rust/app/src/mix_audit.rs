//! Gain-staging audit computed from a `mixer_audit` snapshot, as in
//! `src/ableton_cli/mix_audit.py`.

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remote::py_truthy;

/// Live's 0 dB fader position for track, return and master volumes.
pub const UNITY_VOLUME: f64 = 0.85;

/// Fader values this close to the reference are treated as being on it.
pub const DEFAULT_TOLERANCE: f64 = 0.01;

const REFERENCE_HINT: &str = "Pass --unity-volume and --tolerance in [0.0, 1.0].";

/// Validates that `unity_volume` and `tolerance` are finite values in `[0.0, 1.0]`.
pub fn validate_reference(unity_volume: f64, tolerance: f64) -> Result<(), Stop> {
    if !unity_volume.is_finite() || !(0.0..=1.0).contains(&unity_volume) {
        return Err(AppError::invalid_argument(
            format!(
                "unity_volume must be in [0.0, 1.0], got {}",
                pystr::format_py_float(unity_volume)
            ),
            REFERENCE_HINT,
        )
        .into());
    }
    if !tolerance.is_finite() || !(0.0..=1.0).contains(&tolerance) {
        return Err(AppError::invalid_argument(
            format!(
                "tolerance must be in [0.0, 1.0], got {}",
                pystr::format_py_float(tolerance)
            ),
            REFERENCE_HINT,
        )
        .into());
    }
    Ok(())
}

/// Computes the mix audit summary, normalized track rows, and sorted findings.
pub fn audit_mix(
    payload: &Map<String, Value>,
    unity_volume: f64,
    tolerance: f64,
) -> Result<Map<String, Value>, Stop> {
    validate_reference(unity_volume, tolerance)?;
    let (tracks, return_tracks, master) = payload_parts(payload)?;
    let findings = collect_findings(&tracks, &return_tracks, &master, unity_volume, tolerance)?;
    let summary = build_summary(&findings, &tracks, &return_tracks, unity_volume, tolerance);

    let track_rows: Vec<Value> = tracks.iter().map(|t| Value::Object(track_row(t))).collect();
    let return_rows: Vec<Value> = return_tracks
        .iter()
        .map(|t| Value::Object(track_row(t)))
        .collect();
    let finding_values: Vec<Value> = findings.into_iter().map(Value::Object).collect();

    let mut out = Map::new();
    out.insert("summary".to_string(), Value::Object(summary));
    out.insert("master".to_string(), Value::Object(master));
    out.insert("tracks".to_string(), Value::Array(track_rows));
    out.insert("return_tracks".to_string(), Value::Array(return_rows));
    out.insert("findings".to_string(), Value::Array(finding_values));
    Ok(out)
}

/// Formats the human-readable summary and findings list matching `commands/mixer.py`.
pub fn format_mix_audit(result: &Map<String, Value>) -> String {
    let summary = result.get("summary").and_then(Value::as_object);
    let get_count = |key: &str| -> i64 {
        summary
            .and_then(|m| m.get(key))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let mut lines = vec![format!(
        "mixer audit: {} tracks, {} returns, {} findings ({} errors, {} warnings, {} info)",
        get_count("track_count"),
        get_count("return_track_count"),
        get_count("finding_count"),
        get_count("error_count"),
        get_count("warning_count"),
        get_count("info_count"),
    )];
    if let Some(findings) = result.get("findings").and_then(Value::as_array) {
        for finding in findings {
            let severity = finding
                .get("severity")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_uppercase();
            let code = finding.get("code").and_then(Value::as_str).unwrap_or("");
            let message = finding.get("message").and_then(Value::as_str).unwrap_or("");
            lines.push(format!("  {severity:<7} {code:<20} {message}"));
        }
    }
    lines.join("\n")
}

#[allow(clippy::type_complexity)]
fn payload_parts(
    payload: &Map<String, Value>,
) -> Result<
    (
        Vec<Map<String, Value>>,
        Vec<Map<String, Value>>,
        Map<String, Value>,
    ),
    Stop,
> {
    let tracks = extract_object_list(payload.get("tracks"))?;
    let return_tracks = extract_object_list(payload.get("return_tracks"))?;
    let master = match payload.get("master") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(map)) => map.clone(),
        Some(_) => return Err(Stop::Fallback),
    };
    Ok((tracks, return_tracks, master))
}

fn extract_object_list(raw: Option<&Value>) -> Result<Vec<Map<String, Value>>, Stop> {
    match raw {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(obj) = item.as_object() else {
                    return Err(Stop::Fallback);
                };
                out.push(obj.clone());
            }
            Ok(out)
        }
        Some(_) => Err(Stop::Fallback),
    }
}

fn collect_findings(
    tracks: &[Map<String, Value>],
    return_tracks: &[Map<String, Value>],
    master: &Map<String, Value>,
    unity_volume: f64,
    tolerance: f64,
) -> Result<Vec<Map<String, Value>>, Stop> {
    let mut findings = master_findings(master, unity_volume, tolerance);
    for track in tracks.iter().chain(return_tracks.iter()) {
        track_findings(track, unity_volume, tolerance, &mut findings)?;
    }
    solo_findings(tracks, &mut findings);
    mute_findings(tracks, &mut findings);
    unused_return_findings(return_tracks, tracks, &mut findings)?;
    findings.sort_by_key(finding_order);
    Ok(findings)
}

fn build_summary(
    findings: &[Map<String, Value>],
    tracks: &[Map<String, Value>],
    return_tracks: &[Map<String, Value>],
    unity_volume: f64,
    tolerance: f64,
) -> Map<String, Value> {
    let (mut errors, mut warnings, mut infos) = (0usize, 0usize, 0usize);
    for finding in findings {
        match finding.get("severity").and_then(Value::as_str) {
            Some("error") => errors += 1,
            Some("warning") => warnings += 1,
            Some("info") => infos += 1,
            _ => {}
        }
    }
    let soloed = tracks
        .iter()
        .filter(|t| t.get("solo").is_some_and(py_truthy))
        .count();
    let muted = tracks
        .iter()
        .filter(|t| t.get("mute").is_some_and(py_truthy))
        .count();

    let mut summary = Map::new();
    summary.insert("track_count".to_string(), json!(tracks.len()));
    summary.insert("return_track_count".to_string(), json!(return_tracks.len()));
    summary.insert("finding_count".to_string(), json!(findings.len()));
    summary.insert("error_count".to_string(), json!(errors));
    summary.insert("warning_count".to_string(), json!(warnings));
    summary.insert("info_count".to_string(), json!(infos));
    summary.insert("unity_volume".to_string(), json!(unity_volume));
    summary.insert("tolerance".to_string(), json!(tolerance));
    summary.insert("soloed_track_count".to_string(), json!(soloed));
    summary.insert("muted_track_count".to_string(), json!(muted));
    summary
}

fn master_findings(
    master: &Map<String, Value>,
    unity_volume: f64,
    tolerance: f64,
) -> Vec<Map<String, Value>> {
    let Some(volume) = master.get("volume").and_then(float_or_none) else {
        return Vec::new();
    };
    if !above(volume, unity_volume, tolerance) {
        return Vec::new();
    }
    let mut f = Map::new();
    f.insert("code".to_string(), json!("MASTER_ABOVE_UNITY"));
    f.insert("severity".to_string(), json!("warning"));
    f.insert(
        "message".to_string(),
        json!(format!(
            "master fader is at {volume:.3}, above the {unity_volume:.2} unity reference; the mix is being pushed at the output stage"
        )),
    );
    f.insert("track_index".to_string(), Value::Null);
    f.insert("track_name".to_string(), json!("Master"));
    f.insert("track_kind".to_string(), json!("master"));
    f.insert("value".to_string(), json!(volume));
    vec![f]
}

fn track_findings(
    track: &Map<String, Value>,
    unity_volume: f64,
    tolerance: f64,
    out: &mut Vec<Map<String, Value>>,
) -> Result<(), Stop> {
    if let Some(volume) = track.get("volume").and_then(float_or_none)
        && above(volume, unity_volume, tolerance)
    {
        let label = track_label(track);
        out.push(make_finding(
            "TRACK_ABOVE_UNITY",
            "warning",
            format!("{label} fader is at {volume:.3}, above the {unity_volume:.2} unity reference"),
            track,
            json!(volume),
        ));
    }
    let sends = extract_object_list(track.get("sends"))?;
    for send in sends {
        let Some(value) = send.get("value").and_then(float_or_none) else {
            continue;
        };
        if !above(value, unity_volume, tolerance) {
            continue;
        }
        let send_ref = match send.get("name").filter(|v| py_truthy(v)) {
            Some(name) => py_str(name),
            None => py_str(send.get("index").unwrap_or(&Value::Null)),
        };
        let label = track_label(track);
        out.push(make_finding(
            "SEND_ABOVE_UNITY",
            "warning",
            format!(
                "{label} send {send_ref} is at {value:.3}, above the {unity_volume:.2} unity reference"
            ),
            track,
            json!(value),
        ));
    }
    Ok(())
}

fn solo_findings(tracks: &[Map<String, Value>], out: &mut Vec<Map<String, Value>>) {
    let soloed: Vec<&Map<String, Value>> = tracks
        .iter()
        .filter(|t| t.get("solo").is_some_and(py_truthy))
        .collect();
    if soloed.is_empty() {
        return;
    }
    let names: Vec<String> = soloed.iter().map(|t| track_label(t)).collect();
    let mut f = Map::new();
    f.insert("code".to_string(), json!("SOLO_ACTIVE"));
    f.insert("severity".to_string(), json!("info"));
    f.insert(
        "message".to_string(),
        json!(format!(
            "solo is active on {} track(s): {}",
            soloed.len(),
            names.join(", ")
        )),
    );
    f.insert("track_index".to_string(), Value::Null);
    f.insert("track_name".to_string(), Value::Null);
    f.insert("track_kind".to_string(), Value::Null);
    f.insert("value".to_string(), json!(soloed.len()));
    out.push(f);
}

fn mute_findings(tracks: &[Map<String, Value>], out: &mut Vec<Map<String, Value>>) {
    for track in tracks {
        if track.get("mute").is_some_and(py_truthy) {
            let label = track_label(track);
            out.push(make_finding(
                "TRACK_MUTED",
                "info",
                format!("{label} is muted"),
                track,
                json!(1.0),
            ));
        }
    }
}

fn unused_return_findings(
    return_tracks: &[Map<String, Value>],
    tracks: &[Map<String, Value>],
    out: &mut Vec<Map<String, Value>>,
) -> Result<(), Stop> {
    for (index, return_track) in return_tracks.iter().enumerate() {
        if return_receives_sends(index as i64, tracks)? {
            continue;
        }
        let label = track_label(return_track);
        out.push(make_finding(
            "RETURN_UNUSED",
            "info",
            format!("return track {label} receives no sends from any track"),
            return_track,
            json!(0.0),
        ));
    }
    Ok(())
}

fn return_receives_sends(index: i64, tracks: &[Map<String, Value>]) -> Result<bool, Stop> {
    for track in tracks {
        for send in extract_object_list(track.get("sends"))? {
            let send_index = match send.get("index") {
                None | Some(Value::Null) => -1,
                Some(Value::Number(n)) => n.as_i64().ok_or(Stop::Fallback)?,
                Some(Value::Bool(b)) => i64::from(*b),
                Some(_) => return Err(Stop::Fallback),
            };
            let send_val = send.get("value").and_then(float_or_none).unwrap_or(0.0);
            if send_index == index && send_val > 0.0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn track_row(track: &Map<String, Value>) -> Map<String, Value> {
    let sends = track
        .get("sends")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let max_send = sends
        .iter()
        .filter_map(|s| {
            let obj = s.as_object()?;
            let v = obj.get("value").and_then(float_or_none).unwrap_or(0.0);
            Some(if v == 0.0 { 0.0 } else { v })
        })
        .fold(None::<f64>, |acc, v| {
            Some(match acc {
                None => v,
                Some(cur) => cur.max(v),
            })
        })
        .unwrap_or(0.0);
    let output_type = track
        .get("output")
        .and_then(Value::as_object)
        .and_then(|o| o.get("type"))
        .cloned()
        .unwrap_or(Value::Null);
    let get = |k: &str| track.get(k).cloned().unwrap_or(Value::Null);

    let mut row = Map::new();
    row.insert("index".to_string(), get("index"));
    row.insert("stable_ref".to_string(), get("stable_ref"));
    row.insert("name".to_string(), get("name"));
    row.insert("kind".to_string(), get("kind"));
    row.insert(
        "is_group".to_string(),
        json!(track.get("is_group").is_some_and(py_truthy)),
    );
    row.insert("volume".to_string(), get("volume"));
    row.insert("panning".to_string(), get("panning"));
    row.insert(
        "mute".to_string(),
        json!(track.get("mute").is_some_and(py_truthy)),
    );
    row.insert(
        "solo".to_string(),
        json!(track.get("solo").is_some_and(py_truthy)),
    );
    row.insert("max_send".to_string(), json!(max_send));
    row.insert("output_type".to_string(), output_type);
    row.insert(
        "device_count".to_string(),
        track
            .get("device_count")
            .cloned()
            .unwrap_or_else(|| json!(0)),
    );
    row
}

fn make_finding(
    code: &str,
    severity: &str,
    message: String,
    track: &Map<String, Value>,
    value: Value,
) -> Map<String, Value> {
    let get = |k: &str| track.get(k).cloned().unwrap_or(Value::Null);
    let mut f = Map::new();
    f.insert("code".to_string(), json!(code));
    f.insert("severity".to_string(), json!(severity));
    f.insert("message".to_string(), json!(message));
    f.insert("track_index".to_string(), get("index"));
    f.insert("track_name".to_string(), get("name"));
    f.insert("track_kind".to_string(), get("kind"));
    f.insert("value".to_string(), value);
    f
}

fn finding_order(finding: &Map<String, Value>) -> (u8, i64, String) {
    let severity = match finding.get("severity").and_then(Value::as_str) {
        Some("error") => 0,
        Some("warning") => 1,
        Some("info") => 2,
        _ => 9,
    };
    let track_index = match finding.get("track_index") {
        None | Some(Value::Null) => -1,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(-1),
        _ => -1,
    };
    let code = finding
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (severity, track_index, code)
}

fn track_label(track: &Map<String, Value>) -> String {
    let name = match track.get("name").filter(|v| py_truthy(v)) {
        Some(v) => py_str(v),
        None => format!(
            "track {}",
            py_str(track.get("index").unwrap_or(&Value::Null))
        ),
    };
    match track.get("kind").filter(|v| py_truthy(v)) {
        Some(kind) => format!("{name} ({})", py_str(kind)),
        None => name,
    }
}

fn above(value: f64, unity_volume: f64, tolerance: f64) -> bool {
    value > unity_volume + tolerance
}

fn float_or_none(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                pystr::format_py_float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output;

    fn send(index: i64, value: f64, name: Option<&str>) -> Value {
        json!({
            "index": index,
            "name": name.map(str::to_string).unwrap_or_else(|| format!("Send {index}")),
            "value": value,
        })
    }

    fn track(index: i64, name: &str, kind: &str, volume: f64) -> Map<String, Value> {
        output::object(json!({
            "index": index,
            "stable_ref": format!("track:{index}"),
            "name": name,
            "kind": kind,
            "is_group": false,
            "volume": volume,
            "panning": 0.0,
            "mute": false,
            "solo": false,
            "sends": [],
            "output": {"type": "Master", "channel": "1/2"},
            "device_count": 1,
        }))
    }

    #[test]
    fn clean_mix_reports_no_findings() {
        let payload = output::object(json!({
            "master": {"volume": UNITY_VOLUME, "panning": 0.0},
            "tracks": [track(0, "Bass", "track", UNITY_VOLUME), track(1, "Pad", "track", UNITY_VOLUME)],
            "return_tracks": [],
        }));
        let result = audit_mix(&payload, UNITY_VOLUME, DEFAULT_TOLERANCE)
            .ok()
            .unwrap();
        assert_eq!(result["findings"], json!([]));
        assert_eq!(result["summary"]["track_count"], json!(2));
        assert_eq!(result["summary"]["finding_count"], json!(0));
    }

    #[test]
    fn flags_master_track_send_solo_mute_and_unused_return_sorted() {
        let mut t0 = track(0, "Bass", "track", 0.95);
        t0.insert("mute".to_string(), json!(true));
        let mut t1 = track(1, "Pad", "track", UNITY_VOLUME);
        t1.insert("solo".to_string(), json!(true));
        t1.insert(
            "sends".to_string(),
            json!([send(0, 0.3, Some("Reverb")), send(1, 0.9, Some("Delay"))]),
        );
        let r0 = track(0, "Reverb", "return", UNITY_VOLUME);
        let r1 = track(1, "Delay", "return", UNITY_VOLUME);
        let r2 = track(2, "Empty", "return", UNITY_VOLUME);

        let payload = output::object(json!({
            "master": {"volume": 0.9, "panning": 0.0},
            "tracks": [t0, t1],
            "return_tracks": [r0, r1, r2],
        }));

        let result = audit_mix(&payload, UNITY_VOLUME, DEFAULT_TOLERANCE)
            .ok()
            .unwrap();
        let codes: Vec<&str> = result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["code"].as_str().unwrap())
            .collect();
        assert_eq!(
            codes,
            vec![
                "MASTER_ABOVE_UNITY",
                "TRACK_ABOVE_UNITY",
                "SEND_ABOVE_UNITY",
                "SOLO_ACTIVE",
                "TRACK_MUTED",
                "RETURN_UNUSED",
            ]
        );
        assert_eq!(result["summary"]["warning_count"], json!(3));
        assert_eq!(result["summary"]["info_count"], json!(3));
        let human = format_mix_audit(&result);
        assert!(human.contains("mixer audit: 2 tracks, 3 returns, 6 findings"));
        assert!(human.contains("WARNING TRACK_ABOVE_UNITY"));
    }

    #[test]
    fn tolerance_boundary_and_custom_reference() {
        let payload = output::object(json!({
            "master": {"volume": 0.65},
            "tracks": [track(0, "Bass", "track", UNITY_VOLUME + DEFAULT_TOLERANCE)],
            "return_tracks": [],
        }));
        let res = audit_mix(&payload, UNITY_VOLUME, DEFAULT_TOLERANCE)
            .ok()
            .unwrap();
        assert_eq!(res["findings"], json!([]));

        let err = audit_mix(&payload, 1.5, 0.01).err().unwrap();
        assert!(matches!(
            err,
            Stop::Error(e) if e.code == "INVALID_ARGUMENT" && e.message == "unity_volume must be in [0.0, 1.0], got 1.5"
        ));
    }
}
