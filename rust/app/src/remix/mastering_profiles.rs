//! Mastering target profiles, as in `src/ableton_cli/remix/mastering_profiles.py`.

use serde_json::{Map, Value, json};

use crate::errors::Stop;
use crate::output;

use super::manifest::{default_mastering_targets, remix_error};

const PROFILE_NAMES: [&str; 4] = [
    "anime-club-demo",
    "anime-vocal-forward",
    "broadcast-r128",
    "club-preview",
];

fn build_profile(
    profile: &str,
    integrated_lufs: f64,
    true_peak_dbtp_max: f64,
    crest_db_min: Option<f64>,
    spectrum_profile: &str,
    notes: &str,
) -> Map<String, Value> {
    let mut map = default_mastering_targets();
    map.insert("profile".to_string(), json!(profile));
    map.insert("integrated_lufs".to_string(), json!(integrated_lufs));
    map.insert("true_peak_dbtp_max".to_string(), json!(true_peak_dbtp_max));
    map.insert("crest_db_min".to_string(), json!(crest_db_min));
    map.insert("spectrum_profile".to_string(), json!(spectrum_profile));
    map.insert("notes".to_string(), json!(notes));
    map
}

fn known_profile_targets(profile: &str) -> Option<Map<String, Value>> {
    match profile {
        "anime-club-demo" => Some(build_profile(
            "anime-club-demo",
            -14.0,
            -1.0,
            Some(6.0),
            "anime-club-balanced",
            "Working preset for anime club remix demos; not a platform specification.",
        )),
        "anime-vocal-forward" => Some(build_profile(
            "anime-vocal-forward",
            -15.0,
            -1.0,
            Some(7.0),
            "anime-vocal-forward",
            "Keeps vocal presence as a mix decision before master EQ compensation.",
        )),
        "club-preview" => Some(build_profile(
            "club-preview",
            -12.0,
            -1.0,
            Some(5.5),
            "club-preview",
            "Preview loudness target for club checks; avoid destructive loudness maximization.",
        )),
        "broadcast-r128" => Some(build_profile(
            "broadcast-r128",
            -23.0,
            -1.0,
            None,
            "broadcast-r128",
            "EBU R128 broadcast-oriented profile with programme loudness target -23.0 LUFS.",
        )),
        _ => None,
    }
}

pub fn profile_targets(profile: &str) -> Result<Map<String, Value>, Stop> {
    known_profile_targets(profile).ok_or_else(|| {
        remix_error(
            format!("unknown mastering profile: {profile}"),
            format!("Use one of: {}.", PROFILE_NAMES.join(", ")),
        )
        .into()
    })
}

pub fn list_profiles() -> Map<String, Value> {
    let mut profiles = Vec::with_capacity(PROFILE_NAMES.len());
    for name in PROFILE_NAMES {
        let mut entry = output::object(json!({ "name": name }));
        let target = known_profile_targets(name).expect("known profile");
        for (k, v) in target {
            entry.insert(k, v);
        }
        profiles.push(Value::Object(entry));
    }
    output::object(json!({ "profiles": profiles }))
}
