//! Session capture workflows (`capture.py`).

use std::collections::{BTreeMap, HashSet};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::audio_engine::io::wav_duration_sec;
use crate::client::AbletonClient;
use crate::errors::{AppError, ExitCode, Stop};
use crate::interrupt;
use crate::output;
use crate::pystr;
use crate::remix::mastering::run_mastering_qa;
use crate::remote::{call, internal_error, py_truthy};

const WAIT_PAD_SECONDS: f64 = 1.0;
const RECORDED_START_TOLERANCE_BEATS: f64 = 0.5;
pub const CAPTURE_TAPS: [(&str, &str); 3] = [
    ("pre-fx", "Pre FX"),
    ("post-fx", "Post FX"),
    ("post-mixer", "Post Mixer"),
];

pub trait CaptureClient {
    fn call(&mut self, name: &str, args: Value) -> Result<Map<String, Value>, Stop>;
}

impl CaptureClient for AbletonClient {
    fn call(&mut self, name: &str, args: Value) -> Result<Map<String, Value>, Stop> {
        call(self, name, args)
    }
}

fn capture_invalid(
    message: impl Into<String>,
    hint: &str,
    step: &str,
    extra: Option<Map<String, Value>>,
) -> Stop {
    let mut details = Map::new();
    details.insert("step".to_string(), json!(step));
    if let Some(extra_map) = extra {
        for (k, v) in extra_map {
            details.insert(k, v);
        }
    }
    AppError::with_code(
        "INVALID_ARGUMENT",
        message,
        Some(hint.to_string()),
        ExitCode::InvalidArgument,
        Some(details),
    )
    .into()
}

fn py_repr_opt(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(Value::String(s)) => pystr::repr_str(s),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

fn format_py_g(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

fn tap_channel(tap: &str) -> Option<&'static str> {
    CAPTURE_TAPS
        .iter()
        .find_map(|(k, v)| (*k == tap).then_some(*v))
}

fn sleep_seconds(seconds: f64) {
    if seconds > 0.0 && seconds.is_finite() {
        let deadline = Instant::now() + Duration::from_secs_f64(seconds);
        // Short naps so Ctrl-C ends the wait instead of the whole capture.
        while !interrupt::interrupted() && Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            thread::sleep(remaining.min(Duration::from_millis(50)));
        }
    }
}

fn value_as_f64(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(n)) => n.as_f64(),
        _ => None,
    }
}

fn value_as_i64(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    }
}

struct Recording {
    tempo: f64,
    beats_per_bar: f64,
    wait_seconds: f64,
    recorded_start_beat: f64,
    file_path: String,
}

#[allow(clippy::too_many_arguments)]
fn record_into_slot(
    client: &mut impl CaptureClient,
    track: i64,
    slot: i64,
    bars: f64,
    start: f64,
    wait_fn: &mut dyn FnMut(f64),
    recorded_seconds_fn: &mut dyn FnMut(&str) -> Result<f64, Stop>,
) -> Result<Recording, Stop> {
    let track_ref = json!({"mode": "index", "index": track});
    let song = client.call("song_info", json!({}))?;
    let tempo = value_as_f64(song.get("tempo")).unwrap_or(0.0);
    if tempo <= 0.0 {
        return Err(capture_invalid(
            format!(
                "invalid tempo read from song info: {}",
                pystr::format_py_float(tempo)
            ),
            "Ensure Ableton Live reports a valid tempo before capturing.",
            "read_tempo",
            None,
        ));
    }

    let signature = song.get("signature").and_then(Value::as_object);
    let numerator = signature
        .and_then(|s| value_as_f64(s.get("numerator")))
        .unwrap_or(4.0);
    let denominator = signature
        .and_then(|s| value_as_f64(s.get("denominator")))
        .unwrap_or(4.0);
    let beats_per_bar = numerator * 4.0 / denominator;

    if start < beats_per_bar {
        return Err(capture_invalid(
            format!(
                "start must leave one bar of pre-roll, got {} beats",
                pystr::format_py_float(start)
            ),
            &format!(
                "Use --start >= {} (one bar); recording begins exactly there.",
                format_py_g(beats_per_bar)
            ),
            "validate_start",
            None,
        ));
    }

    // Live ignores a playhead moved while stopped, and firing a clip from a stopped
    // transport restarts the song at 0. Start playback first, move one bar before start, then fire.
    client.call(
        "track_arm_set",
        json!({"track_ref": track_ref, "value": true}),
    )?;
    let started = client
        .call("transport_play", json!({}))
        .and_then(|_| {
            client.call(
                "transport_position_set",
                json!({"beats": start - beats_per_bar}),
            )
        })
        .and_then(|_| client.call("fire_clip", json!({"track": track, "clip": slot})));
    if let Err(err) = started {
        // A failure after playback started must not leave Live playing; best effort so
        // the original error survives.
        let _ = client.call("transport_stop", json!({}));
        return Err(err);
    }

    let seconds_per_bar = beats_per_bar * 60.0 / tempo;
    let wait_seconds = bars * seconds_per_bar;
    wait_fn(seconds_per_bar + wait_seconds + WAIT_PAD_SECONDS);
    let interrupted = interrupt::interrupted();
    // Stop even when Ctrl-C cut the wait short: an interrupted capture must not leave
    // Live playing the clip it was recording. Errors are ignored on the interrupt path
    // so the caller still reports the interrupt.
    let stop_res = client.call("stop_clip", json!({"track": track, "clip": slot}));
    let transport_res = client.call("transport_stop", json!({}));
    if interrupted {
        return Err(internal_error());
    }
    stop_res?;
    transport_res?;
    let stop_song = client.call("song_info", json!({}))?;
    let stop_beat = value_as_f64(stop_song.get("current_time")).unwrap_or(0.0);

    let file_info = client.call("clip_file_path_get", json!({"track": track, "clip": slot}))?;
    let Some(file_path) = file_info
        .get("file_path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return Err(capture_invalid(
            "Recording produced no file path",
            "Confirm the track was armed, its input routed, and recording started.",
            "read_file_path",
            None,
        ));
    };

    let duration_sec = recorded_seconds_fn(&file_path)?;
    // Python `round(x, 3)` rounds the exact binary value half to even, as `{:.3}` does.
    let recorded_start: f64 = format!("{:.3}", stop_beat - duration_sec * tempo / 60.0)
        .parse()
        .expect("formatted float parses");
    Ok(Recording {
        tempo,
        beats_per_bar,
        wait_seconds,
        recorded_start_beat: recorded_start,
        file_path,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn capture_session_with(
    client: &mut impl CaptureClient,
    track: i64,
    slot: i64,
    bars: f64,
    start: f64,
    set_routing: bool,
    qa_project: Option<&str>,
    wait_fn: &mut dyn FnMut(f64),
    recorded_seconds_fn: &mut dyn FnMut(&str) -> Result<f64, Stop>,
) -> Result<Map<String, Value>, Stop> {
    if bars <= 0.0 {
        return Err(capture_invalid(
            format!("bars must be > 0, got {}", pystr::format_py_float(bars)),
            "Use --bars > 0.",
            "validate_bars",
            None,
        ));
    }

    let track_ref = json!({"mode": "index", "index": track});
    let track_info = client.call("get_track_info", json!({"track_ref": track_ref}))?;
    if !track_info.get("is_audio_track").is_some_and(py_truthy) {
        return Err(capture_invalid(
            format!("track {track} is not an audio track"),
            "Target an audio track for resampling capture.",
            "validate_track_is_audio",
            None,
        ));
    }

    let routing = client.call("track_routing_input_get", json!({"track_ref": track_ref}))?;
    let current_type_val = routing
        .get("current")
        .and_then(Value::as_object)
        .and_then(|c| c.get("type"));
    if current_type_val.and_then(Value::as_str) != Some("Resampling") {
        if !set_routing {
            return Err(capture_invalid(
                format!(
                    "track {track} input routing is {}, not 'Resampling'",
                    py_repr_opt(current_type_val)
                ),
                &format!(
                    "Pass --set-routing to set it automatically, or run: \
ableton-cli track routing input set Resampling <channel> --track-index {track}"
                ),
                "check_routing",
                None,
            ));
        }
        let available_val = routing
            .get("available")
            .and_then(Value::as_object)
            .and_then(|a| a.get("types"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        let has_resampling = available_val
            .as_array()
            .is_some_and(|types| types.iter().any(|v| v.as_str() == Some("Resampling")));
        if !has_resampling {
            return Err(capture_invalid(
                "'Resampling' is not an available input routing type for this track",
                "Resampling routing requires another track/bus to resample from.",
                "set_routing",
                Some(output::object(json!({"available_types": available_val}))),
            ));
        }
        client.call(
            "track_routing_input_set",
            json!({
                "track_ref": track_ref,
                "routing_type": "Resampling",
                "routing_channel": Value::Null,
            }),
        )?;
    }

    let recording = record_into_slot(
        client,
        track,
        slot,
        bars,
        start,
        wait_fn,
        recorded_seconds_fn,
    )?;

    if (recording.recorded_start_beat - start).abs() > RECORDED_START_TOLERANCE_BEATS {
        return Err(capture_invalid(
            format!(
                "recording began at beat {}, not at start beat {}",
                pystr::format_py_float(recording.recorded_start_beat),
                pystr::format_py_float(start),
            ),
            "Set Live's global launch quantization to 1 Bar, then capture again.",
            "verify_recorded_start",
            Some(output::object(json!({
                "recorded_start_beat": recording.recorded_start_beat,
                "requested_start_beat": start,
                "file_path": recording.file_path,
            }))),
        ));
    }

    let mut result = output::object(json!({
        "track": track,
        "slot": slot,
        "bars": bars,
        "tempo": recording.tempo,
        "wait_seconds": recording.wait_seconds,
        "recorded_start_beat": recording.recorded_start_beat,
        "file_path": recording.file_path,
    }));

    if let Some(project) = qa_project {
        let qa = run_mastering_qa(project, Some(&recording.file_path), false)?;
        result.insert("qa".to_string(), Value::Object(qa));
    }

    Ok(result)
}

pub fn capture_session(
    client: &mut impl CaptureClient,
    track: i64,
    slot: i64,
    bars: f64,
    start: f64,
    set_routing: bool,
    qa_project: Option<&str>,
) -> Result<Map<String, Value>, Stop> {
    let mut wait = sleep_seconds;
    let mut rec_sec = wav_duration_sec;
    capture_session_with(
        client,
        track,
        slot,
        bars,
        start,
        set_routing,
        qa_project,
        &mut wait,
        &mut rec_sec,
    )
}

fn soloed_track_names(client: &mut impl CaptureClient) -> Result<Vec<String>, Stop> {
    let tracks_resp = client.call("tracks_list", json!({}))?;
    let returns_resp = client.call("return_tracks_list", json!({}))?;
    let mut soloed = Vec::new();
    for item in tracks_resp
        .get("tracks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .chain(
            returns_resp
                .get("return_tracks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
    {
        if item.get("solo").is_some_and(py_truthy) {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            soloed.push(name);
        }
    }
    Ok(soloed)
}

fn bypass_main_devices<C: CaptureClient>(
    client: &mut C,
    bypassed: &mut Vec<i64>,
) -> Result<(), Stop> {
    let list = client.call("master_devices_list", json!({}))?;
    let devices = list
        .get("devices")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for device in devices {
        let Some(index) = value_as_i64(device.get("index")) else {
            continue;
        };
        let device_ref = json!({"mode": "index", "index": index});
        let active_resp = client.call(
            "device_active_get",
            json!({"track_ref": {"mode": "main"}, "device_ref": device_ref}),
        )?;
        if active_resp.get("active").is_some_and(py_truthy) {
            client.call(
                "device_active_set",
                json!({"track_ref": {"mode": "main"}, "device_ref": device_ref, "value": false}),
            )?;
            bypassed.push(index);
        }
    }

    Ok(())
}

/// Details key that marks a cleanup failure reported after Ctrl-C.
const INTERRUPTED_CLEANUP: &str = "interrupted_cleanup";

/// Picks the error once a body and its cleanup have run. After Ctrl-C the body's error
/// only means "interrupted", so a cleanup failure wins: it names what is left in Live.
fn finish_cleanup<T>(
    body_res: Result<T, Stop>,
    cleanup_err: Option<Stop>,
    interrupted: bool,
    left_behind: &str,
) -> Result<T, Stop> {
    match (body_res, cleanup_err) {
        (Ok(val), None) => Ok(val),
        (body_res, Some(Stop::Error(mut err))) if interrupted => {
            // Keep what an inner cleanup already reported as left behind.
            let left = match body_res {
                Err(Stop::Error(prev)) => match prev
                    .details
                    .as_ref()
                    .and_then(|d| d.get(INTERRUPTED_CLEANUP))
                    .and_then(Value::as_str)
                {
                    Some(prev_left) => format!("{prev_left}; {left_behind}"),
                    None => left_behind.to_string(),
                },
                _ => left_behind.to_string(),
            };
            let hint = format!("Capture was interrupted and cleanup failed: {left}.");
            err.hint = Some(match err.hint.take().filter(|h| !h.is_empty()) {
                Some(original) => format!("{hint} {original}"),
                None => hint,
            });
            err.details
                .get_or_insert_with(Default::default)
                .insert(INTERRUPTED_CLEANUP.to_string(), json!(left));
            Err(Stop::Error(err))
        }
        (Ok(_), Some(err)) | (Err(err), _) => Err(err),
    }
}

/// True when the result is a cleanup failure that must be shown even after Ctrl-C.
pub fn is_interrupted_cleanup_error<T>(res: &Result<T, Stop>) -> bool {
    matches!(res, Err(Stop::Error(err))
        if err.details.as_ref().is_some_and(|d| d.contains_key(INTERRUPTED_CLEANUP)))
}

fn with_main_devices_bypassed<C: CaptureClient, T>(
    client: &mut C,
    enabled: bool,
    body: impl FnOnce(&mut C) -> Result<T, Stop>,
) -> Result<(T, Vec<i64>), Stop> {
    let mut bypassed = Vec::new();
    // A failure part-way must still restore the devices already turned off.
    let bypass_res = if enabled {
        bypass_main_devices(client, &mut bypassed)
    } else {
        Ok(())
    };

    let body_res = bypass_res.and_then(|()| body(client));
    let mut cleanup_err = None;
    for &index in &bypassed {
        if let Err(err) = client.call(
            "device_active_set",
            json!({
                "track_ref": {"mode": "main"},
                "device_ref": {"mode": "index", "index": index},
                "value": true,
            }),
        ) && cleanup_err.is_none()
        {
            cleanup_err = Some(err);
        }
    }

    let left_behind = format!("main track devices {bypassed:?} may still be turned off");
    finish_cleanup(
        body_res,
        cleanup_err,
        interrupt::interrupted(),
        &left_behind,
    )
    .map(|val| (val, bypassed))
}

fn capture_into_temporary_track(
    client: &mut impl CaptureClient,
    bars: f64,
    start: f64,
    wait_fn: &mut dyn FnMut(f64),
    recorded_seconds_fn: &mut dyn FnMut(&str) -> Result<f64, Stop>,
) -> Result<String, Stop> {
    let created = client.call("create_audio_track", json!({"index": -1}))?;
    // The track already exists, so rerunning the original here would create a second one.
    let temporary = value_as_i64(created.get("index")).ok_or_else(internal_error)?;

    let body_res = (|| -> Result<String, Stop> {
        // Keep the capture track silent so it never feeds the resampling bus.
        client.call(
            "track_volume_set",
            json!({"track_ref": {"mode": "index", "index": temporary}, "value": 0.0}),
        )?;
        let cap = capture_session_with(
            client,
            temporary,
            0,
            bars,
            start,
            true,
            None,
            wait_fn,
            recorded_seconds_fn,
        )?;
        Ok(cap
            .get("file_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string())
    })();

    let delete_res = client.call("tracks_delete", json!({"track": temporary}));
    let left_behind = format!("temporary track {temporary} may remain in the Live set");
    finish_cleanup(
        body_res,
        delete_res.err(),
        interrupt::interrupted(),
        &left_behind,
    )
}

fn capture_soloed(
    client: &mut impl CaptureClient,
    track: i64,
    bars: f64,
    start: f64,
    wait_fn: &mut dyn FnMut(f64),
    recorded_seconds_fn: &mut dyn FnMut(&str) -> Result<f64, Stop>,
) -> Result<String, Stop> {
    let track_ref = json!({"mode": "index", "index": track});
    client.call(
        "track_solo_set",
        json!({"track_ref": track_ref, "value": true}),
    )?;
    let body_res = capture_into_temporary_track(client, bars, start, wait_fn, recorded_seconds_fn);
    let unsolo_res = client.call(
        "track_solo_set",
        json!({"track_ref": track_ref, "value": false}),
    );
    let left_behind = format!("track {track} may still be soloed");
    finish_cleanup(
        body_res,
        unsolo_res.err(),
        interrupt::interrupted(),
        &left_behind,
    )
}

fn validate_capture_tracks(
    client: &mut impl CaptureClient,
    tracks: &[i64],
) -> Result<BTreeMap<i64, String>, Stop> {
    if tracks.is_empty() {
        return Err(capture_invalid(
            "capture-tracks needs at least one --track-index",
            "Pass --track-index once per track to capture.",
            "validate_tracks",
            None,
        ));
    }
    let mut seen = HashSet::new();
    for &track in tracks {
        if !seen.insert(track) {
            return Err(capture_invalid(
                format!("duplicate track index: {track}"),
                "Pass each --track-index once.",
                "validate_tracks",
                None,
            ));
        }
    }

    let listing = client.call("tracks_list", json!({}))?;
    let mut names = BTreeMap::new();
    for item in listing
        .get("tracks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(idx), Some(name)) = (
            value_as_i64(item.get("index")),
            item.get("name").and_then(Value::as_str),
        ) {
            names.insert(idx, name.to_string());
        }
    }
    for &track in tracks {
        if !names.contains_key(&track) {
            return Err(capture_invalid(
                format!("track index {track} does not exist"),
                "Use 'tracks list' to find track indexes.",
                "validate_tracks",
                None,
            ));
        }
    }

    let soloed = soloed_track_names(client)?;
    if !soloed.is_empty() {
        return Err(capture_invalid(
            "tracks are already soloed; a solo capture would include them",
            "Unsolo every track, then run capture-tracks again.",
            "check_solo",
            Some(output::object(json!({"soloed_tracks": soloed}))),
        ));
    }
    Ok(names)
}

pub fn capture_tracks_with(
    client: &mut impl CaptureClient,
    tracks: &[i64],
    bars: f64,
    start: f64,
    bypass_main_devices: bool,
    wait_fn: &mut dyn FnMut(f64),
    recorded_seconds_fn: &mut dyn FnMut(&str) -> Result<f64, Stop>,
) -> Result<Map<String, Value>, Stop> {
    let names = validate_capture_tracks(client, tracks)?;
    let chosen: Vec<&str> = tracks.iter().map(|t| names[t].as_str()).collect();

    let (captures, bypassed) = with_main_devices_bypassed(client, bypass_main_devices, |c| {
        let mut out = Vec::with_capacity(tracks.len());
        for &track in tracks {
            let name = &names[&track];
            let count = chosen.iter().filter(|&&n| n == name.as_str()).count();
            let label = if count == 1 {
                name.clone()
            } else {
                format!("{track}:{name}")
            };
            let file_path = capture_soloed(c, track, bars, start, wait_fn, recorded_seconds_fn)?;
            out.push(json!({
                "track_index": track,
                "track_name": name,
                "label": label,
                "file_path": file_path,
            }));
        }
        Ok(out)
    })?;

    Ok(output::object(json!({
        "start": start,
        "bars": bars,
        "bypassed_main_devices": bypassed,
        "captures": captures,
    })))
}

pub fn capture_tracks(
    client: &mut impl CaptureClient,
    tracks: &[i64],
    bars: f64,
    start: f64,
    bypass_main_devices: bool,
) -> Result<Map<String, Value>, Stop> {
    let mut wait = sleep_seconds;
    let mut rec_sec = wav_duration_sec;
    capture_tracks_with(
        client,
        tracks,
        bars,
        start,
        bypass_main_devices,
        &mut wait,
        &mut rec_sec,
    )
}

pub fn capture_mix_with(
    client: &mut impl CaptureClient,
    bars: f64,
    start: f64,
    bypass_main_devices: bool,
    wait_fn: &mut dyn FnMut(f64),
    recorded_seconds_fn: &mut dyn FnMut(&str) -> Result<f64, Stop>,
) -> Result<Map<String, Value>, Stop> {
    let soloed = soloed_track_names(client)?;
    if !soloed.is_empty() {
        return Err(capture_invalid(
            "tracks are already soloed; the mix capture would hear only them",
            "Unsolo every track, then run capture-mix again.",
            "check_solo",
            Some(output::object(json!({"soloed_tracks": soloed}))),
        ));
    }
    let (file_path, bypassed) = with_main_devices_bypassed(client, bypass_main_devices, |c| {
        capture_into_temporary_track(c, bars, start, wait_fn, recorded_seconds_fn)
    })?;

    Ok(output::object(json!({
        "start": start,
        "bars": bars,
        "bypassed_main_devices": bypassed,
        "file_path": file_path,
    })))
}

pub fn capture_mix(
    client: &mut impl CaptureClient,
    bars: f64,
    start: f64,
    bypass_main_devices: bool,
) -> Result<Map<String, Value>, Stop> {
    let mut wait = sleep_seconds;
    let mut rec_sec = wav_duration_sec;
    capture_mix_with(
        client,
        bars,
        start,
        bypass_main_devices,
        &mut wait,
        &mut rec_sec,
    )
}

fn input_type_for(
    client: &mut impl CaptureClient,
    temporary_ref: &Value,
    track: i64,
    name: &str,
) -> Result<String, Stop> {
    let routing = client.call(
        "track_routing_input_get",
        json!({"track_ref": temporary_ref}),
    )?;
    let available_val = routing
        .get("available")
        .and_then(Value::as_object)
        .and_then(|a| a.get("types"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let numbered = format!("{}-{}", track + 1, name);
    if let Some(types) = available_val.as_array() {
        for candidate in [name, numbered.as_str()] {
            let count = types
                .iter()
                .filter(|v| v.as_str() == Some(candidate))
                .count();
            if count == 1 {
                return Ok(candidate.to_string());
            }
        }
    }
    Err(capture_invalid(
        format!(
            "track {track} ({}) is not a unique input routing type",
            pystr::repr_str(name)
        ),
        "Give the source track a unique name, then capture again.",
        "set_routing",
        Some(output::object(json!({"available_types": available_val}))),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn capture_direct_with(
    client: &mut impl CaptureClient,
    track: i64,
    tap: &str,
    bars: f64,
    start: f64,
    wait_fn: &mut dyn FnMut(f64),
    recorded_seconds_fn: &mut dyn FnMut(&str) -> Result<f64, Stop>,
) -> Result<Map<String, Value>, Stop> {
    let Some(tap_label) = tap_channel(tap) else {
        return Err(capture_invalid(
            format!(
                "tap must be one of pre-fx, post-fx, post-mixer, got {}",
                pystr::repr_str(tap)
            ),
            "Use --tap pre-fx, post-fx or post-mixer.",
            "validate_tap",
            None,
        ));
    };
    if bars <= 0.0 {
        return Err(capture_invalid(
            format!("bars must be > 0, got {}", pystr::format_py_float(bars)),
            "Use --bars > 0.",
            "validate_bars",
            None,
        ));
    }

    let listing = client.call("tracks_list", json!({}))?;
    let mut names = BTreeMap::new();
    for item in listing
        .get("tracks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(idx), Some(name)) = (
            value_as_i64(item.get("index")),
            item.get("name").and_then(Value::as_str),
        ) {
            names.insert(idx, name.to_string());
        }
    }
    let Some(source_name) = names.get(&track).cloned() else {
        return Err(capture_invalid(
            format!("track index {track} does not exist"),
            "Use 'tracks list' to find track indexes.",
            "validate_tracks",
            None,
        ));
    };

    let created = client.call("create_audio_track", json!({"index": -1}))?;
    // The track already exists, so rerunning the original here would create a second one.
    let temporary = value_as_i64(created.get("index")).ok_or_else(internal_error)?;
    let temporary_ref = json!({"mode": "index", "index": temporary});

    let body_res = (|| -> Result<Recording, Stop> {
        // Keeps the copy out of the main output while the source is monitored.
        client.call(
            "track_volume_set",
            json!({"track_ref": temporary_ref, "value": 0.0}),
        )?;
        let source = input_type_for(client, &temporary_ref, track, &source_name)?;
        client.call(
            "track_routing_input_set",
            json!({
                "track_ref": temporary_ref,
                "routing_type": source,
                "routing_channel": tap_label,
            }),
        )?;
        record_into_slot(
            client,
            temporary,
            0,
            bars,
            start,
            wait_fn,
            recorded_seconds_fn,
        )
    })();

    let disarm_res = client.call(
        "track_arm_set",
        json!({"track_ref": temporary_ref, "value": false}),
    );
    let delete_res = client.call("tracks_delete", json!({"track": temporary}));

    let left_behind = format!("temporary track {temporary} may remain in the Live set");
    let recording = finish_cleanup(
        body_res,
        disarm_res.err().or(delete_res.err()),
        interrupt::interrupted(),
        &left_behind,
    )?;

    let bar_index = (recording.recorded_start_beat / recording.beats_per_bar).round_ties_even();
    let start_beat = bar_index * recording.beats_per_bar;

    Ok(output::object(json!({
        "file_path": recording.file_path,
        "source_track": {"index": track, "name": source_name},
        "tap": tap,
        "start_beat": start_beat,
    })))
}

pub fn capture_direct(
    client: &mut impl CaptureClient,
    track: i64,
    tap: &str,
    bars: f64,
    start: f64,
) -> Result<Map<String, Value>, Stop> {
    let mut wait = sleep_seconds;
    let mut rec_sec = wav_duration_sec;
    capture_direct_with(client, track, tap, bars, start, &mut wait, &mut rec_sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeLive {
        calls: Vec<(String, Value)>,
        tracks: Vec<(String, bool)>,
        returns: Vec<(String, bool)>,
        main_devices_active: Vec<bool>,
        is_audio_track: bool,
        current_routing_type: String,
        available_routing_types: Vec<String>,
        tempo: f64,
        signature: (i64, i64),
        file_path: Option<String>,
        stop_beat: f64,
        stopped: bool,
        // (command, 1-based occurrence) that returns an error.
        fail_on: Option<(&'static str, usize)>,
    }

    impl FakeLive {
        fn new() -> Self {
            Self {
                calls: Vec::new(),
                tracks: vec![("Kick".to_string(), false), ("Lead".to_string(), false)],
                returns: vec![("Reverb".to_string(), false)],
                main_devices_active: vec![],
                is_audio_track: true,
                current_routing_type: "Resampling".to_string(),
                available_routing_types: vec![
                    "Ext. In".to_string(),
                    "Resampling".to_string(),
                    "Kick".to_string(),
                    "Lead".to_string(),
                ],
                tempo: 120.0,
                signature: (4, 4),
                file_path: Some("/tmp/capture/Track 1.wav".to_string()),
                stop_beat: 96.0,
                stopped: false,
                fail_on: None,
            }
        }
    }

    impl CaptureClient for FakeLive {
        fn call(&mut self, name: &str, args: Value) -> Result<Map<String, Value>, Stop> {
            self.calls.push((name.to_string(), args.clone()));
            if let Some((failing, nth)) = self.fail_on
                && failing == name
                && self.calls.iter().filter(|(n, _)| n == name).count() == nth
            {
                return Err(internal_error());
            }
            let out = match name {
                "get_track_info" => json!({
                    "is_audio_track": self.is_audio_track,
                    "is_midi_track": !self.is_audio_track,
                }),
                "track_routing_input_get" => json!({
                    "current": {"type": self.current_routing_type, "channel": "1/2"},
                    "available": {"types": self.available_routing_types, "channels": ["1/2"]},
                }),
                "track_routing_input_set" => {
                    self.current_routing_type = args["routing_type"]
                        .as_str()
                        .unwrap_or("Resampling")
                        .to_string();
                    json!({})
                }
                "song_info" => json!({
                    "tempo": self.tempo,
                    "is_playing": !self.stopped,
                    "current_time": if self.stopped { self.stop_beat } else { 0.0 },
                    "signature": {"numerator": self.signature.0, "denominator": self.signature.1},
                }),
                "transport_stop" => {
                    self.stopped = true;
                    json!({})
                }
                "clip_file_path_get" => json!({
                    "track": args["track"],
                    "clip": args["clip"],
                    "file_path": self.file_path,
                }),
                "tracks_list" => {
                    let list: Vec<Value> = self
                        .tracks
                        .iter()
                        .enumerate()
                        .map(|(i, (n, s))| json!({"index": i, "name": n, "solo": s}))
                        .collect();
                    json!({"tracks": list})
                }
                "return_tracks_list" => {
                    let list: Vec<Value> = self
                        .returns
                        .iter()
                        .enumerate()
                        .map(|(i, (n, s))| json!({"index": i, "name": n, "solo": s}))
                        .collect();
                    json!({"return_tracks": list})
                }
                "create_audio_track" => {
                    let idx = self.tracks.len();
                    self.tracks.push(("Audio".to_string(), false));
                    self.stopped = false;
                    json!({"index": idx, "name": "Audio", "kind": "audio"})
                }
                "tracks_delete" => {
                    let idx = args["track"].as_u64().unwrap() as usize;
                    self.tracks.remove(idx);
                    json!({"deleted": idx})
                }
                "track_solo_set" => {
                    let idx = args["track_ref"]["index"].as_u64().unwrap() as usize;
                    self.tracks[idx].1 = args["value"].as_bool().unwrap();
                    json!({})
                }
                "master_devices_list" => {
                    let list: Vec<Value> = (0..self.main_devices_active.len())
                        .map(|i| json!({"index": i, "name": format!("Device {i}")}))
                        .collect();
                    json!({"devices": list})
                }
                "device_active_get" => {
                    let idx = args["device_ref"]["index"].as_u64().unwrap() as usize;
                    json!({"device": idx, "active": self.main_devices_active[idx]})
                }
                "device_active_set" => {
                    let idx = args["device_ref"]["index"].as_u64().unwrap() as usize;
                    self.main_devices_active[idx] = args["value"].as_bool().unwrap();
                    json!({})
                }
                _ => json!({}),
            };
            Ok(output::object(out))
        }
    }

    fn timeout_err() -> Stop {
        AppError::timeout("cleanup timed out", "Check Live.").into()
    }

    fn app_err<T>(res: &Result<T, Stop>) -> &AppError {
        match res {
            Err(Stop::Error(err)) => err,
            _ => panic!("expected an error"),
        }
    }

    #[test]
    fn cleanup_failure_is_reported_after_an_interrupt() {
        // No interrupt: the body's error wins, and a cleanup error after success is reported.
        let res = finish_cleanup::<()>(Err(internal_error()), Some(timeout_err()), false, "x");
        assert_eq!(app_err(&res).code, "INTERNAL_ERROR");
        let res = finish_cleanup(Ok(()), Some(timeout_err()), false, "x");
        assert_eq!(app_err(&res).code, "TIMEOUT");
        assert!(!is_interrupted_cleanup_error(&res));

        // Interrupted without a cleanup failure: stays a silent interrupt.
        let res = finish_cleanup::<()>(Err(internal_error()), None, true, "x");
        assert!(!is_interrupted_cleanup_error(&res));

        // Interrupted with a cleanup failure: the cleanup error names what is left behind.
        let inner = finish_cleanup::<()>(
            Err(internal_error()),
            Some(timeout_err()),
            true,
            "temporary track 2 may remain in the Live set",
        );
        assert!(is_interrupted_cleanup_error(&inner));
        let err = app_err(&inner);
        assert_eq!(err.code, "TIMEOUT");
        assert_eq!(
            err.hint.as_deref(),
            Some(
                "Capture was interrupted and cleanup failed: temporary track 2 may remain in the Live set. Check Live."
            )
        );

        // An outer cleanup failure keeps the inner one's report.
        let outer = finish_cleanup(
            inner,
            Some(timeout_err()),
            true,
            "track 0 may still be soloed",
        );
        let details = app_err(&outer).details.as_ref().unwrap();
        assert_eq!(
            details[INTERRUPTED_CLEANUP],
            "temporary track 2 may remain in the Live set; track 0 may still be soloed"
        );
    }

    #[test]
    fn capture_session_stops_the_transport_when_firing_the_clip_fails() {
        let mut live = FakeLive::new();
        live.fail_on = Some(("fire_clip", 1));
        let mut rec = |_p: &str| Ok(0.0);
        let res = capture_session_with(
            &mut live,
            0,
            0,
            8.0,
            32.0,
            false,
            None,
            &mut |_s| {},
            &mut rec,
        );
        assert!(res.is_err());
        assert_eq!(live.calls.last().unwrap().0, "transport_stop");
    }

    #[test]
    fn main_device_bypass_is_restored_when_it_fails_part_way() {
        let mut live = FakeLive::new();
        live.main_devices_active = vec![true, true];
        live.fail_on = Some(("device_active_get", 2));
        let res = with_main_devices_bypassed(&mut live, true, |_client| Ok(()));
        assert!(res.is_err());
        assert_eq!(live.main_devices_active, vec![true, true]);
    }

    #[test]
    fn capture_session_sequence_pre_roll_and_tolerance_check() {
        let mut live = FakeLive::new();
        live.stop_beat = 96.0;
        let mut waits = Vec::new();
        let mut rec = |_p: &str| Ok((96.0 - 32.0) * 60.0 / 120.0);
        let res = capture_session_with(
            &mut live,
            0,
            0,
            8.0,
            32.0,
            false,
            None,
            &mut |s| waits.push(s),
            &mut rec,
        )
        .ok()
        .unwrap();

        let names: Vec<&str> = live.calls.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "get_track_info",
                "track_routing_input_get",
                "song_info",
                "track_arm_set",
                "transport_play",
                "transport_position_set",
                "fire_clip",
                "stop_clip",
                "transport_stop",
                "song_info",
                "clip_file_path_get",
            ]
        );
        assert_eq!(waits, vec![2.0 + 16.0 + 1.0]);
        assert_eq!(res["recorded_start_beat"], json!(32.0));
        assert_eq!(res["file_path"], json!("/tmp/capture/Track 1.wav"));

        // Recording started late -> verify_recorded_start error with details.
        let mut live_late = FakeLive::new();
        live_late.stop_beat = 100.0;
        let mut rec_late = |_p: &str| Ok((100.0 - 36.0) * 60.0 / 120.0);
        match capture_session_with(
            &mut live_late,
            0,
            0,
            1.0,
            32.0,
            false,
            None,
            &mut |_| {},
            &mut rec_late,
        ) {
            Err(Stop::Error(e)) => {
                let d = e.details.unwrap();
                assert_eq!(d["step"], json!("verify_recorded_start"));
                assert_eq!(d["recorded_start_beat"], json!(36.0));
                assert_eq!(d["requested_start_beat"], json!(32.0));
            }
            _ => panic!("expected capture error"),
        }
    }

    #[test]
    fn capture_tracks_bypasses_restores_and_cleans_up_on_error() {
        let mut live = FakeLive::new();
        live.main_devices_active = vec![true, false, true];
        live.stop_beat = 336.0;
        let mut rec = |_p: &str| Ok((336.0 - 304.0) * 60.0 / 120.0);

        let res = capture_tracks_with(&mut live, &[0, 1], 8.0, 304.0, true, &mut |_| {}, &mut rec)
            .ok()
            .unwrap();

        assert_eq!(res["bypassed_main_devices"], json!([0, 2]));
        assert_eq!(live.main_devices_active, vec![true, false, true]);
        assert_eq!(live.tracks.len(), 2);
        assert!(live.tracks.iter().all(|(_, solo)| !*solo));

        // Failure midway still restores solo, deletes temp track, and restores main devices.
        let mut live_err = FakeLive::new();
        live_err.main_devices_active = vec![true];
        live_err.file_path = None;
        let err = capture_tracks_with(&mut live_err, &[0], 8.0, 304.0, true, &mut |_| {}, &mut rec)
            .err()
            .unwrap();
        assert!(matches!(
            err,
            Stop::Error(e) if e.details.as_ref().unwrap()["step"] == "read_file_path"
        ));
        assert_eq!(live_err.main_devices_active, vec![true]);
        assert_eq!(live_err.tracks.len(), 2);
        assert!(!live_err.tracks[0].1);
    }

    #[test]
    fn capture_direct_and_capture_mix_behaviors() {
        let mut live = FakeLive::new();
        live.available_routing_types = vec!["Ext. In".to_string(), "1-Kick".to_string()];
        live.stop_beat = 112.0;
        let mut rec = |_p: &str| Ok((112.0 - 100.02) * 60.0 / 120.0);

        let res = capture_direct_with(&mut live, 0, "post-mixer", 4.0, 96.0, &mut |_| {}, &mut rec)
            .ok()
            .unwrap();
        assert_eq!(res["start_beat"], json!(100.0));
        assert_eq!(res["source_track"], json!({"index": 0, "name": "Kick"}));
        assert_eq!(live.tracks.len(), 2);
        let tail: Vec<&str> = live
            .calls
            .iter()
            .rev()
            .take(2)
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(tail, vec!["tracks_delete", "track_arm_set"]);

        // capture_mix refuses when a return track is soloed.
        let mut live_solo = FakeLive::new();
        live_solo.returns[0].1 = true;
        match capture_mix_with(&mut live_solo, 4.0, 4.0, false, &mut |_| {}, &mut rec) {
            Err(Stop::Error(e)) => {
                assert_eq!(e.code, "INVALID_ARGUMENT");
                assert_eq!(e.details.unwrap()["soloed_tracks"], json!(["Reverb"]));
            }
            _ => panic!("expected capture error"),
        }
    }
}
