//! The `song` command group, as in `commands/song.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::commands::Executed;
use crate::errors::{AppError, Stop};
use crate::gui::{live_set, macos};
use crate::pystr;
use crate::remote::{call, executed, parse_int_arg, parse_value_options, py_strip};
use crate::runtime::{Runtime, execute_command};
use crate::song_build;

const ROOT_HINT: &str = "Use a pitch class 0..11 (0 = C) or a note name such as C, F#, Bb.";

pub enum Song {
    Info,
    New,
    Undo,
    UndoStep(String),
    Redo,
    Capture,
    Save(String),
    ExportAudio(String),
    ScaleGet,
    ScaleSet {
        root: Option<String>,
        name: Option<String>,
        mode: Option<bool>,
    },
    Build {
        spec: String,
        plan: bool,
    },
}

fn parse_build(args: &[String]) -> Option<Song> {
    let mut spec: Option<String> = None;
    let mut plan = false;
    let mut after_double_dash = false;
    for token in args {
        if after_double_dash {
            if spec.is_some() {
                return None;
            }
            spec = Some(token.clone());
        } else if token == "--" {
            after_double_dash = true;
        } else if token == "--plan" {
            if plan {
                return None;
            }
            plan = true;
        } else if token.starts_with('-') || spec.is_some() {
            return None;
        } else {
            spec = Some(token.clone());
        }
    }
    Some(Song::Build { spec: spec?, plan })
}

/// The `--path` option; a leading `-` would make click read the value as an option.
fn path_arg(args: &[String]) -> Option<String> {
    let path = parse_value_options(args, &["--path"])?.pop()??;
    (!path.starts_with('-')).then_some(path)
}

fn parse_scale_set(args: &[String]) -> Option<Song> {
    let mut mode = None;
    let mut others = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        let flag = match arg.as_str() {
            "--mode" => true,
            "--no-mode" => false,
            _ => {
                others.push(arg.clone());
                continue;
            }
        };
        // a flag after a value-taking option would be that option's value
        let after_option = i > 0 && matches!(args[i - 1].as_str(), "--root" | "--name");
        if mode.is_some() || after_option {
            return None;
        }
        mode = Some(flag);
    }
    let mut values = parse_value_options(&others, &["--root", "--name"])?;
    let name = values.pop()?;
    let root = values.pop()?;
    if name.as_deref().is_some_and(|n| n.starts_with('-')) {
        return None;
    }
    Some(Song::ScaleSet { root, name, mode })
}

pub fn parse(args: &[String]) -> Option<Song> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["info"] => Some(Song::Info),
        ["new"] => Some(Song::New),
        ["undo"] => Some(Song::Undo),
        ["undo-step", "--", action] => Some(Song::UndoStep((*action).to_string())),
        ["undo-step", action] if !action.starts_with('-') => {
            Some(Song::UndoStep((*action).to_string()))
        }
        ["redo"] => Some(Song::Redo),
        ["capture"] => Some(Song::Capture),
        ["save", ..] => path_arg(&args[1..]).map(Song::Save),
        ["export", "audio", ..] => path_arg(&args[2..]).map(Song::ExportAudio),
        ["scale", "get"] => Some(Song::ScaleGet),
        ["scale", "set", ..] => parse_scale_set(&args[2..]),
        ["build", ..] => parse_build(&args[1..]),
        _ => None,
    }
}

impl Song {
    fn name(&self) -> &'static str {
        match self {
            Self::Info => "song info",
            Self::New => "song new",
            Self::Undo => "song undo",
            Self::UndoStep(_) => "song undo-step",
            Self::Redo => "song redo",
            Self::Capture => "song capture",
            Self::Save(_) => "song save",
            Self::ExportAudio(_) => "song export audio",
            Self::ScaleGet => "song scale get",
            Self::ScaleSet { .. } => "song scale set",
            Self::Build { .. } => "song build",
        }
    }

    fn args(&self) -> Value {
        match self {
            Self::UndoStep(action) => json!({ "action": action }),
            Self::Save(path) | Self::ExportAudio(path) => json!({ "path": path }),
            Self::ScaleSet { root, name, mode } => {
                json!({ "root": root, "name": name, "mode": mode })
            }
            Self::Build { spec, plan } => {
                json!({ "spec": pystr::path_str(spec), "plan": plan })
            }
            _ => json!({}),
        }
    }
}

/// Whether Live's own menus should replace a failed Remote Script call: only when Live's API
/// lacks the method, outside headless mode, on macOS.
fn gui_replaces(headless: bool, error: &AppError) -> bool {
    let reason = error
        .details
        .as_ref()
        .and_then(|details| details.get("reason"))
        .and_then(Value::as_str);
    !headless && macos::is_macos() && reason == Some("not_supported_by_live_api")
}

fn with_gui_fallback(
    headless: bool,
    mut client: AbletonClient,
    name: &str,
    args: Value,
    gui: impl FnOnce() -> Result<Map<String, Value>, Stop>,
) -> Result<Map<String, Value>, Stop> {
    match call(&mut client, name, args) {
        Err(Stop::Error(error)) if gui_replaces(headless, &error) => {
            // An open connection deadlocks Live while it loads or saves a Set.
            drop(client);
            gui()
        }
        other => other,
    }
}

fn non_empty(name: &str, value: &str, hint: &str) -> Result<String, AppError> {
    // `parse` leaves text whose Python and Rust whitespace differ to the original
    match py_strip(value).filter(|text| !text.is_empty()) {
        Some(text) => Ok(text.to_string()),
        None => Err(AppError::invalid_argument(
            format!("{name} must not be empty"),
            hint,
        )),
    }
}

/// `_parse_root_note` in `song.py`.
fn parse_root_note(root: &str) -> Result<i64, AppError> {
    let stripped = root.trim();
    let digits = stripped.strip_prefix('-').unwrap_or(stripped);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return match parse_int_arg(stripped, true) {
            Some(value) if (0..=11).contains(&value) => Ok(value),
            // `None` is a number past i64, which is out of range too.
            _ => Err(AppError::invalid_argument(
                format!("root must be 0..11 or a note name, got {root}"),
                ROOT_HINT,
            )),
        };
    }
    let pitch_class = match stripped.to_ascii_lowercase().as_str() {
        "c" => 0,
        "c#" | "db" => 1,
        "d" => 2,
        "d#" | "eb" => 3,
        "e" => 4,
        "f" => 5,
        "f#" | "gb" => 6,
        "g" => 7,
        "g#" | "ab" => 8,
        "a" => 9,
        "a#" | "bb" => 10,
        "b" => 11,
        _ => {
            return Err(AppError::invalid_argument(
                format!("Unknown root note: {root}"),
                ROOT_HINT,
            ));
        }
    };
    Ok(pitch_class)
}

/// `tracks_list` rows carry no devices, so they are merged in from `tracks_detail`; without
/// them every apply reloads the instrument on an existing track.
fn tracks_with_devices(snapshot: &Map<String, Value>) -> Map<String, Value> {
    let mut payload = snapshot
        .get("tracks_list")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let details = snapshot.get("tracks_detail").and_then(Value::as_array);
    if let Some(rows) = payload.get_mut("tracks").and_then(Value::as_array_mut) {
        for row in rows {
            let index = row.get("index").and_then(Value::as_i64);
            let devices = details
                .into_iter()
                .flatten()
                .find(|detail| detail.get("index").and_then(Value::as_i64) == index)
                .and_then(|detail| detail.get("devices"))
                .cloned()
                .unwrap_or_else(|| json!([]));
            if let Some(row) = row.as_object_mut() {
                row.insert("devices".to_string(), devices);
            }
        }
    }
    payload
}

pub fn execute(command: &Song, runtime: &Runtime) -> Option<ExitCode> {
    execute_command(runtime, command.name(), command.args(), || {
        if let Song::Build { spec, plan } = command {
            let loaded = song_build::load_song_spec(spec)?;
            let mut client = runtime.client()?;
            let snapshot = call(&mut client, "session_snapshot", json!({}))?;
            let song_info = snapshot
                .get("song_info")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let tracks_payload = tracks_with_devices(&snapshot);
            let scenes_payload = snapshot
                .get("scenes_list")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut occupied: std::collections::HashMap<i64, Vec<i64>> =
                std::collections::HashMap::new();
            if let Some(details) = snapshot.get("tracks_detail").and_then(Value::as_array) {
                for track in details {
                    let Some(track) = track.as_object() else {
                        continue;
                    };
                    let Some(index) = track.get("index").and_then(Value::as_i64) else {
                        continue;
                    };
                    let clips: Vec<i64> = track
                        .get("clips")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|clip| clip.get("index").and_then(Value::as_i64))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !clips.is_empty() {
                        occupied.insert(index, clips);
                    }
                }
            }
            let scale = call(&mut client, "song_scale_get", json!({}))?;
            let built = {
                let mut reader = |track: i64, clip: i64| -> Result<Option<Map<String, Value>>, crate::errors::Stop> {
                    // Read errors propagate so a timeout is not reported as a non-MIDI clip.
                    let props = call(
                        &mut client,
                        "clip_props_get",
                        json!({ "track": track, "clip": clip }),
                    )?;
                    if props.get("is_midi_clip") == Some(&Value::Bool(false)) {
                        return Ok(None);
                    }
                    let payload = call(
                        &mut client,
                        "get_clip_notes",
                        json!({ "track": track, "clip": clip }),
                    )?;
                    let mut state = Map::new();
                    state.insert(
                        "length".to_string(),
                        props.get("length").cloned().unwrap_or(json!(0.0)),
                    );
                    state.insert(
                        "loop_start".to_string(),
                        props.get("loop_start").cloned().unwrap_or(Value::Null),
                    );
                    state.insert(
                        "notes".to_string(),
                        payload.get("notes").cloned().unwrap_or(json!([])),
                    );
                    Ok(Some(state))
                };
                let mut session = song_build::SessionState {
                    scale: Some(&scale),
                    occupied: Some(&occupied),
                    clip_notes: Some(&mut reader),
                };
                song_build::compile_song_build_plan(
                    &loaded,
                    &song_info,
                    &tracks_payload,
                    &scenes_payload,
                    &mut session,
                )?
            };
            let in_sync = built
                .get("in_sync")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut out = Map::new();
            out.insert("spec".to_string(), Value::String(pystr::path_str(spec)));
            if *plan || in_sync {
                out.insert("applied".to_string(), Value::Bool(false));
                for (k, v) in built {
                    out.insert(k, v);
                }
            } else {
                out.insert("applied".to_string(), Value::Bool(true));
                let steps = built.get("steps").cloned().unwrap_or_else(|| json!([]));
                for (k, v) in built {
                    out.insert(k, v);
                }
                let batch = call(&mut client, "execute_batch", json!({ "steps": steps }))?;
                out.insert("batch".to_string(), Value::Object(batch));
            }
            return Ok(Executed {
                result: out,
                human: None,
            });
        }

        let mut client = runtime.client()?;
        let ping = || runtime.client().is_ok_and(|mut fresh| fresh.ping().is_ok());
        match command {
            Song::New => {
                return executed(with_gui_fallback(
                    runtime.headless,
                    client,
                    "song_new",
                    json!({}),
                    || live_set::new_set(ping),
                )?);
            }
            Song::Save(path) => {
                let path = non_empty(
                    "path",
                    path,
                    "Pass a non-empty --path for the destination .als file.",
                )?;
                return executed(with_gui_fallback(
                    runtime.headless,
                    client,
                    "song_save",
                    json!({ "path": path }),
                    || live_set::save_set_as(&path),
                )?);
            }
            Song::ExportAudio(path) => {
                let path = non_empty("path", path, "Pass a non-empty --path for exported audio.")?;
                return executed(with_gui_fallback(
                    runtime.headless,
                    client,
                    "song_export_audio",
                    json!({ "path": path }),
                    || live_set::export_audio(&path, ping),
                )?);
            }
            _ => {}
        }
        let client = &mut client;
        let result = match command {
            Song::Info => call(client, "song_info", json!({}))?,
            Song::Undo => call(client, "song_undo", json!({}))?,
            Song::UndoStep(action) => call(client, "song_undo_step", json!({ "action": action }))?,
            Song::Redo => call(client, "song_redo", json!({}))?,
            Song::Capture => call(client, "capture_and_insert_scene", json!({}))?,
            Song::ScaleGet => call(client, "song_scale_get", json!({}))?,
            Song::ScaleSet { root, name, mode } => {
                if root.is_none() && name.is_none() && mode.is_none() {
                    return Err(AppError::invalid_argument(
                        "song scale set requires at least one of --root, --name, --mode",
                        "Pass the scale fields to change.",
                    )
                    .into());
                }
                let scale_name = match name {
                    None => None,
                    Some(name) => Some(non_empty("name", name, "Pass a non-empty scale name.")?),
                };
                let root_note = match root {
                    None => None,
                    Some(root) => Some(parse_root_note(root)?),
                };
                call(
                    client,
                    "song_scale_set",
                    json!({ "root_note": root_note, "scale_name": scale_name, "scale_mode": mode }),
                )?
            }
            Song::Build { .. } | Song::New | Song::Save(_) | Song::ExportAudio(_) => {
                unreachable!("handled above")
            }
        };
        executed(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn gui_replaces_only_live_api_gaps_outside_headless() {
        let remote = |reason: &str| {
            AppError::remote_error(&crate::output::object(json!({
                "code": "INVALID_ARGUMENT",
                "message": "Song save API is not available in Live API",
                "details": {"reason": reason},
            })))
        };
        let missing = remote("not_supported_by_live_api");
        assert_eq!(gui_replaces(false, &missing), macos::is_macos());
        assert!(!gui_replaces(true, &missing));
        assert!(!gui_replaces(false, &remote("other")));
    }

    #[test]
    fn tracks_with_devices_merges_devices_from_tracks_detail() {
        let snapshot = crate::output::object(json!({
            "tracks_list": {"tracks": [{"index": 0, "name": "Bass"}, {"index": 1, "name": "Pad"}]},
            "tracks_detail": [{"index": 0, "devices": [{"index": 0, "name": "Operator"}]}],
        }));
        let tracks = tracks_with_devices(&snapshot);
        assert_eq!(tracks["tracks"][0]["devices"][0]["name"], "Operator");
        assert_eq!(tracks["tracks"][1]["devices"], json!([]));
    }

    #[test]
    fn parse_covers_the_group_and_declines_the_rest() {
        assert!(matches!(
            parse(&words("undo-step begin")),
            Some(Song::UndoStep(a)) if a == "begin"
        ));
        assert!(matches!(
            parse(&words("undo-step -- end")),
            Some(Song::UndoStep(a)) if a == "end"
        ));
        assert!(matches!(parse(&words("info")), Some(Song::Info)));
        assert!(
            matches!(parse(&words("save --path /a.als")), Some(Song::Save(p)) if p == "/a.als")
        );
        assert!(matches!(
            parse(&words("export audio --path=x.wav")),
            Some(Song::ExportAudio(_))
        ));
        assert!(matches!(
            parse(&words("scale set --no-mode --root -3 --name=Minor")),
            Some(Song::ScaleSet { root: Some(r), name: Some(n), mode: Some(false) }) if r == "-3" && n == "Minor"
        ));
        assert!(matches!(
            parse(&words("build ./song.toml --plan")),
            Some(Song::Build { spec, plan: true }) if spec == "./song.toml"
        ));
        assert!(matches!(
            parse(&words("build --plan spec.json")),
            Some(Song::Build { spec, plan: true }) if spec == "spec.json"
        ));
        assert!(matches!(
            parse(&words("build spec.json")),
            Some(Song::Build { spec, plan: false }) if spec == "spec.json"
        ));
        assert!(matches!(
            parse(&words("build -- -spec.json")),
            Some(Song::Build { spec, plan: false }) if spec == "-spec.json"
        ));
        for line in [
            "",
            "build",
            "build --help",
            "build spec.json --help",
            "build spec.json extra",
            "build --plan --plan spec.json",
            "build -spec.json",
            "info now",
            "undo-step",
            "undo-step --help",
            "save",
            "save /a.als",
            "save --path -x",
            "export audio",
            "scale set --root --mode",
            "scale set --mode --no-mode",
            "scale set --name -x",
            "scale set --mode=true",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }

    #[test]
    fn root_notes_follow_the_original() {
        assert_eq!(parse_root_note(" 11 ").unwrap(), 11);
        assert_eq!(parse_root_note("Bb").unwrap(), 10);
        assert_eq!(parse_root_note("F#").unwrap(), 6);
        assert!(parse_root_note("12").is_err() && parse_root_note("-3").is_err());
        assert!(parse_root_note("H").is_err() && parse_root_note("").is_err());
        for (root, message) in [
            ("--3", "Unknown root note: --3"),
            ("é", "Unknown root note: é"),
            (
                "99999999999999999999",
                "root must be 0..11 or a note name, got 99999999999999999999",
            ),
        ] {
            assert!(matches!(
                parse(&words(&format!("scale set --root={root}"))),
                Some(Song::ScaleSet { root: Some(r), .. }) if r == root
            ));
            let error = parse_root_note(root).unwrap_err();
            assert_eq!(
                (error.code.as_ref(), error.message.as_str()),
                ("INVALID_ARGUMENT", message)
            );
        }
    }
}
