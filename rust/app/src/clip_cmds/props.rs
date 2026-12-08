//! Clip properties, loop, marker, warp, warp-marker, gain, transpose, and file commands,
//! as in `commands/clip/_props_commands.py` and `warp_conform.py`.

use std::collections::BTreeSet;
use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode as AppExitCode, Stop};
use crate::notes::{require_absolute_path, require_non_negative_float};
use crate::output;
use crate::pystr;
use crate::remote::{call, executed, parse_int_arg, parse_signed_float_arg};
use crate::runtime::{Runtime, execute_command};

use super::{
    parse_mixed_args, parse_track_clip_from_pos, parse_track_clip_pos, repr_arg, run_track_clip,
    take_val, validate_track_and_clip,
};

pub enum PropsCmd {
    PropsGet {
        track: i64,
        clip: i64,
    },
    LoopSet {
        track: i64,
        clip: i64,
        start: f64,
        end: f64,
        enabled: String,
    },
    MarkerSet {
        track: i64,
        clip: i64,
        start_marker: f64,
        end_marker: f64,
    },
    WarpGet {
        track: i64,
        clip: i64,
    },
    WarpSet {
        track: i64,
        clip: i64,
        enabled: String,
        mode: Option<String>,
    },
    WarpConform {
        track: i64,
        clip: i64,
        source_bpm: f64,
        target_bpm: f64,
        profile: String,
        markers: String,
        verify: bool,
        force_large_stretch: bool,
    },
    WarpMarkerList {
        track: i64,
        clip: i64,
    },
    WarpMarkerAdd {
        track: i64,
        clip: i64,
        beat_time: f64,
        sample_time: Option<f64>,
    },
    WarpMarkerMove {
        track: i64,
        clip: i64,
        beat_time: f64,
        distance: f64,
    },
    WarpMarkerRemove {
        track: i64,
        clip: i64,
        beat_time: f64,
    },
    GainSet {
        track: i64,
        clip: i64,
        db: f64,
    },
    TransposeSet {
        track: i64,
        clip: i64,
        semitones: i64,
    },
    FileReplace {
        track: i64,
        clip: i64,
        audio_path: String,
    },
    FilePathGet {
        track: i64,
        clip: i64,
    },
}

fn parse_loop_set(rest: &[String]) -> Option<PropsCmd> {
    let mut start: Option<f64> = None;
    let mut end: Option<f64> = None;
    let mut enabled: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--start" if start.is_none() => {
            start = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--end" if end.is_none() => {
            end = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--enabled" if enabled.is_none() => {
            enabled = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::LoopSet {
        track,
        clip,
        start: start?,
        end: end?,
        enabled: enabled?,
    })
}

fn parse_marker_set(rest: &[String]) -> Option<PropsCmd> {
    let mut start_marker: Option<f64> = None;
    let mut end_marker: Option<f64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--start-marker" if start_marker.is_none() => {
            start_marker = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--end-marker" if end_marker.is_none() => {
            end_marker = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::MarkerSet {
        track,
        clip,
        start_marker: start_marker?,
        end_marker: end_marker?,
    })
}

fn parse_warp_set(rest: &[String]) -> Option<PropsCmd> {
    let mut enabled: Option<String> = None;
    let mut mode: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--enabled" if enabled.is_none() => {
            enabled = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--mode" if mode.is_none() => {
            mode = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::WarpSet {
        track,
        clip,
        enabled: enabled?,
        mode,
    })
}

fn parse_warp_conform(rest: &[String]) -> Option<PropsCmd> {
    let mut source_bpm: Option<f64> = None;
    let mut target_bpm: Option<f64> = None;
    let mut profile: Option<String> = None;
    let mut markers: Option<String> = None;
    let mut verify = false;
    let mut force_large_stretch = false;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--source-bpm" if source_bpm.is_none() => {
            source_bpm = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--target-bpm" if target_bpm.is_none() => {
            target_bpm = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--profile" if profile.is_none() => {
            profile = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--markers" if markers.is_none() => {
            markers = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--verify" if inline.is_none() && !verify => {
            verify = true;
            Some(())
        }
        "--force-large-stretch" if inline.is_none() && !force_large_stretch => {
            force_large_stretch = true;
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::WarpConform {
        track,
        clip,
        source_bpm: source_bpm?,
        target_bpm: target_bpm?,
        profile: profile.unwrap_or_else(|| "full-mix".to_string()),
        markers: markers.unwrap_or_else(|| "two-point".to_string()),
        verify,
        force_large_stretch,
    })
}

fn parse_warp_marker_add(rest: &[String]) -> Option<PropsCmd> {
    let mut beat_time: Option<f64> = None;
    let mut sample_time: Option<f64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--beat-time" if beat_time.is_none() => {
            beat_time = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--sample-time" if sample_time.is_none() => {
            sample_time = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::WarpMarkerAdd {
        track,
        clip,
        beat_time: beat_time?,
        sample_time,
    })
}

fn parse_warp_marker_move(rest: &[String]) -> Option<PropsCmd> {
    let mut beat_time: Option<f64> = None;
    let mut distance: Option<f64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--beat-time" if beat_time.is_none() => {
            beat_time = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--distance" if distance.is_none() => {
            distance = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::WarpMarkerMove {
        track,
        clip,
        beat_time: beat_time?,
        distance: distance?,
    })
}

fn parse_warp_marker_remove(rest: &[String]) -> Option<PropsCmd> {
    let mut beat_time: Option<f64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--beat-time" if beat_time.is_none() => {
            beat_time = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::WarpMarkerRemove {
        track,
        clip,
        beat_time: beat_time?,
    })
}

fn parse_gain_set(rest: &[String]) -> Option<PropsCmd> {
    let mut db: Option<f64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--db" if db.is_none() => {
            db = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::GainSet {
        track,
        clip,
        db: db?,
    })
}

fn parse_transpose_set(rest: &[String]) -> Option<PropsCmd> {
    let mut semitones: Option<i64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--semitones" if semitones.is_none() => {
            semitones = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::TransposeSet {
        track,
        clip,
        semitones: semitones?,
    })
}

fn parse_file_replace(rest: &[String]) -> Option<PropsCmd> {
    let mut audio_path: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--audio-path" if audio_path.is_none() => {
            audio_path = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(PropsCmd::FileReplace {
        track,
        clip,
        audio_path: audio_path?,
    })
}

pub fn parse(args: &[String]) -> Option<PropsCmd> {
    let (head, tail) = args.split_first()?;
    let (sub, rest) = tail.split_first()?;
    match (head.as_str(), sub.as_str()) {
        ("props", "get") => {
            let (track, clip) = parse_track_clip_pos(rest)?;
            Some(PropsCmd::PropsGet { track, clip })
        }
        ("loop", "set") => parse_loop_set(rest),
        ("marker", "set") => parse_marker_set(rest),
        ("warp", "get") => {
            let (track, clip) = parse_track_clip_pos(rest)?;
            Some(PropsCmd::WarpGet { track, clip })
        }
        ("warp", "set") => parse_warp_set(rest),
        ("warp", "conform") => parse_warp_conform(rest),
        ("warp-marker", "list") => {
            let (track, clip) = parse_track_clip_pos(rest)?;
            Some(PropsCmd::WarpMarkerList { track, clip })
        }
        ("warp-marker", "add") => parse_warp_marker_add(rest),
        ("warp-marker", "move") => parse_warp_marker_move(rest),
        ("warp-marker", "remove") => parse_warp_marker_remove(rest),
        ("gain", "set") => parse_gain_set(rest),
        ("transpose", "set") => parse_transpose_set(rest),
        ("file", "replace") => parse_file_replace(rest),
        ("file", "path") => {
            let (act, rest2) = rest.split_first()?;
            if act != "get" {
                return None;
            }
            let (track, clip) = parse_track_clip_pos(rest2)?;
            Some(PropsCmd::FilePathGet { track, clip })
        }
        _ => None,
    }
}

fn bool_option(name: &str, value: &str) -> Result<bool, Stop> {
    let normalized = pystr::strip(value).to_lowercase();
    match normalized.as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => {
            let shown = repr_arg(value)?;
            Err(AppError::invalid_argument(
                format!("{name} must be true or false, got {shown}"),
                &format!("Pass --{name} true or --{name} false."),
            )
            .into())
        }
    }
}

fn invalid_with_details(
    message: impl Into<String>,
    hint: impl Into<String>,
    details: Value,
) -> Stop {
    let details_map = match details {
        Value::Object(map) => Some(map),
        _ => None,
    };
    AppError::with_code(
        "INVALID_ARGUMENT",
        message,
        Some(hint.into()),
        AppExitCode::InvalidArgument,
        details_map,
    )
    .into()
}

fn warp_mode_value(mode: &str) -> Option<i64> {
    match mode {
        "beats" => Some(0),
        "tones" => Some(1),
        "texture" => Some(2),
        "re-pitch" => Some(3),
        "complex" => Some(4),
        "rex" => Some(5),
        "complex-pro" => Some(6),
        _ => None,
    }
}

fn warp_profile_modes(profile: &str) -> Option<&'static [&'static str]> {
    match profile {
        "full-mix" => Some(&["complex-pro", "complex"]),
        "vocal" => Some(&["complex-pro", "tones"]),
        "drums" => Some(&["beats", "re-pitch"]),
        "bass" => Some(&["tones", "complex"]),
        "pad" => Some(&["texture", "complex"]),
        "fx" => Some(&["texture", "re-pitch"]),
        "pitch-locked-draft" => Some(&["complex", "beats"]),
        "artifact-min" => Some(&["re-pitch", "complex"]),
        _ => None,
    }
}

fn warp_mode_matches(actual: Option<&Value>, expected_mode: &str) -> bool {
    let Some(expected_val) = warp_mode_value(expected_mode) else {
        return false;
    };
    let Some(val) = actual else {
        return false;
    };
    if val.as_str() == Some(expected_mode) {
        return true;
    }
    if let Some(i) = val.as_i64().filter(|_| !val.is_boolean()) {
        return i == expected_val;
    }
    if let Some(b) = val.as_bool() {
        return i64::from(b) == expected_val;
    }
    if let Some(f) = val.as_f64() {
        return f.is_finite() && (f as i64) == expected_val;
    }
    if let Some(s) = val.as_str()
        && let Ok(parsed) = pystr::strip(s).parse::<i64>()
    {
        return parsed == expected_val;
    }
    false
}

struct WarpConformReq<'a> {
    track: i64,
    clip: i64,
    source_bpm: f64,
    target_bpm: f64,
    profile: &'a str,
    markers: &'a str,
    verify: bool,
    force_large_stretch: bool,
}

fn run_warp_conform(
    runtime: &Runtime,
    req: WarpConformReq<'_>,
) -> Result<crate::commands::Executed, Stop> {
    let WarpConformReq {
        track,
        clip,
        source_bpm,
        target_bpm,
        profile,
        markers,
        verify,
        force_large_stretch,
    } = req;
    if source_bpm <= 0.0 {
        return Err(invalid_with_details(
            "source_bpm must be greater than 0",
            "Pass a positive --source-bpm value.",
            json!({ "value": source_bpm }),
        ));
    }
    if target_bpm <= 0.0 {
        return Err(invalid_with_details(
            "target_bpm must be greater than 0",
            "Pass a positive --target-bpm value.",
            json!({ "value": target_bpm }),
        ));
    }
    if !matches!(markers, "none" | "two-point") {
        return Err(invalid_with_details(
            format!("unsupported marker strategy: {markers}"),
            "Use --markers none or --markers two-point.",
            json!({ "markers": markers }),
        ));
    }

    let mut client = runtime.client()?;
    let initial = call(
        &mut client,
        "clip_warp_get",
        json!({ "track": track, "clip": clip }),
    )?;
    let mut available_warp_modes = Vec::new();
    let mut available_set = BTreeSet::new();
    if let Some(raw_modes) = initial.get("available_warp_modes") {
        let Some(arr) = raw_modes.as_array() else {
            return Err(Stop::Fallback);
        };
        for item in arr {
            let Some(val) = item.as_i64().filter(|_| !item.is_boolean()) else {
                return Err(Stop::Fallback);
            };
            available_warp_modes.push(val);
            available_set.insert(val);
        }
    }

    let Some(preferred) = warp_profile_modes(profile) else {
        return Err(invalid_with_details(
            format!("unsupported warp profile: {profile}"),
            "Use one of: artifact-min, bass, drums, full-mix, fx, pad, pitch-locked-draft, vocal.",
            json!({ "profile": profile }),
        ));
    };
    let selected_mode = preferred
        .iter()
        .copied()
        .find(|m| warp_mode_value(m).is_some_and(|v| available_set.contains(&v)))
        .ok_or_else(|| {
            invalid_with_details(
                format!("no warp mode is available for profile: {profile}"),
                "Inspect clip warp get and choose a profile supported by available_warp_modes.",
                json!({
                    "profile": profile,
                    "preferred_modes": preferred,
                    "available_warp_modes": available_warp_modes,
                }),
            )
        })?;

    let ratio = target_bpm / source_bpm;
    let mut warnings: Vec<String> = if (0.97..=1.03).contains(&ratio) {
        Vec::new()
    } else if (0.80..0.90).contains(&ratio) || (ratio > 1.11 && ratio <= 1.25) {
        vec!["large_stretch_risk".to_string()]
    } else if !(0.80..=1.25).contains(&ratio) {
        if !force_large_stretch {
            return Err(invalid_with_details(
                "BPM stretch ratio is too large",
                "Pass --force-large-stretch if this destructive-sounding stretch is intentional.",
                json!({
                    "ratio": ratio,
                    "source_bpm": source_bpm,
                    "target_bpm": target_bpm,
                }),
            ));
        }
        vec!["extreme_stretch_risk".to_string()]
    } else {
        vec!["moderate_stretch_risk".to_string()]
    };

    call(
        &mut client,
        "clip_warp_set",
        json!({ "track": track, "clip": clip, "enabled": true }),
    )?;
    let mode_readback = call(
        &mut client,
        "clip_warp_set",
        json!({ "track": track, "clip": clip, "enabled": true, "mode": selected_mode }),
    )?;

    let mut marker_count: i64 = 0;
    let mut marker_beats: Vec<f64> = Vec::new();
    if markers == "two-point" {
        let props = call(
            &mut client,
            "clip_props_get",
            json!({ "track": track, "clip": clip }),
        )?;
        let clip_length = match props.get("length") {
            None => 0.0,
            Some(v) => v
                .as_f64()
                .filter(|_| !v.is_boolean())
                .ok_or(Stop::Fallback)?,
        };
        let mut planned = vec![0.0];
        if clip_length > 0.0 {
            planned.push(clip_length);
        } else {
            warnings.push("clip_length_unavailable_for_second_marker".to_string());
        }
        for beat_time in planned {
            if beat_time < 0.0 {
                continue;
            }
            call(
                &mut client,
                "clip_warp_marker_add",
                json!({ "track": track, "clip": clip, "beat_time": beat_time }),
            )?;
            marker_beats.push(beat_time);
            marker_count += 1;
        }
    }

    let mut verified = false;
    let mut marker_readback: Option<Map<String, Value>> = None;
    let readback = if verify {
        let rb = call(
            &mut client,
            "clip_warp_get",
            json!({ "track": track, "clip": clip }),
        )?;
        if rb.get("warping") != Some(&Value::Bool(true)) {
            return Err(invalid_with_details(
                "warp conform verification failed: warping is not enabled",
                "Retry after Live has processed the clip warp state.",
                json!({ "readback": rb }),
            ));
        }
        if !warp_mode_matches(rb.get("warp_mode"), selected_mode) {
            return Err(invalid_with_details(
                "warp conform verification failed: warp_mode did not match selected mode",
                "Retry after Live has processed the clip warp mode.",
                json!({ "selected_mode": selected_mode, "readback": rb }),
            ));
        }
        if markers != "none" {
            marker_readback = Some(call(
                &mut client,
                "clip_warp_marker_list",
                json!({ "track": track, "clip": clip }),
            )?);
        }
        verified = true;
        rb
    } else {
        mode_readback
    };

    executed(output::object(json!({
        "track": track,
        "clip": clip,
        "source_bpm": source_bpm,
        "target_bpm": target_bpm,
        "ratio": ratio,
        "profile": profile,
        "selected_warp_mode": selected_mode,
        "fallback_reason": Value::Null,
        "available_warp_modes": available_warp_modes,
        "markers": {
            "strategy": markers,
            "count": marker_count,
            "beat_times": marker_beats,
        },
        "verified": verified,
        "warnings": warnings,
        "readback": readback,
        "marker_readback": marker_readback,
    })))
}

pub fn execute(cmd: &PropsCmd, runtime: &Runtime) -> Option<ExitCode> {
    match cmd {
        PropsCmd::PropsGet { track, clip } => {
            run_track_clip(runtime, "clip props get", "clip_props_get", *track, *clip)
        }
        PropsCmd::LoopSet {
            track,
            clip,
            start,
            end,
            enabled,
        } => execute_command(
            runtime,
            "clip loop set",
            json!({ "track": track, "clip": clip, "start": start, "end": end, "enabled": enabled }),
            || {
                let valid_start =
                    require_non_negative_float("start", *start, "Use a non-negative --start.")?;
                let valid_end =
                    require_non_negative_float("end", *end, "Use a non-negative --end.")?;
                if valid_end <= valid_start {
                    return Err(AppError::invalid_argument(
                        "end must be greater than start",
                        "Pass an --end greater than --start.",
                    )
                    .into());
                }
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_enabled = bool_option("enabled", enabled)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_loop_set",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "start": valid_start,
                        "end": valid_end,
                        "enabled": valid_enabled,
                    }),
                )?)
            },
        ),
        PropsCmd::MarkerSet {
            track,
            clip,
            start_marker,
            end_marker,
        } => execute_command(
            runtime,
            "clip marker set",
            json!({
                "track": track,
                "clip": clip,
                "start_marker": start_marker,
                "end_marker": end_marker,
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_start = require_non_negative_float(
                    "start_marker",
                    *start_marker,
                    "Use a non-negative --start-marker.",
                )?;
                let valid_end = require_non_negative_float(
                    "end_marker",
                    *end_marker,
                    "Use a non-negative --end-marker.",
                )?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_marker_set",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "start_marker": valid_start,
                        "end_marker": valid_end,
                    }),
                )?)
            },
        ),
        PropsCmd::WarpGet { track, clip } => {
            run_track_clip(runtime, "clip warp get", "clip_warp_get", *track, *clip)
        }
        PropsCmd::WarpSet {
            track,
            clip,
            enabled,
            mode,
        } => execute_command(
            runtime,
            "clip warp set",
            json!({ "track": track, "clip": clip, "enabled": enabled, "mode": mode }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_enabled = bool_option("enabled", enabled)?;
                let mut wire = Map::new();
                wire.insert("track".into(), json!(valid_track));
                wire.insert("clip".into(), json!(valid_clip));
                wire.insert("enabled".into(), json!(valid_enabled));
                if let Some(m) = mode {
                    wire.insert("mode".into(), json!(m));
                }
                let mut client = runtime.client()?;
                executed(call(&mut client, "clip_warp_set", Value::Object(wire))?)
            },
        ),
        PropsCmd::WarpConform {
            track,
            clip,
            source_bpm,
            target_bpm,
            profile,
            markers,
            verify,
            force_large_stretch,
        } => execute_command(
            runtime,
            "clip warp conform",
            json!({
                "track": track,
                "clip": clip,
                "source_bpm": source_bpm,
                "target_bpm": target_bpm,
                "profile": profile,
                "markers": markers,
                "verify": verify,
                "force_large_stretch": force_large_stretch,
            }),
            || {
                run_warp_conform(
                    runtime,
                    WarpConformReq {
                        track: *track,
                        clip: *clip,
                        source_bpm: *source_bpm,
                        target_bpm: *target_bpm,
                        profile,
                        markers,
                        verify: *verify,
                        force_large_stretch: *force_large_stretch,
                    },
                )
            },
        ),
        PropsCmd::WarpMarkerList { track, clip } => run_track_clip(
            runtime,
            "clip warp-marker list",
            "clip_warp_marker_list",
            *track,
            *clip,
        ),
        PropsCmd::WarpMarkerAdd {
            track,
            clip,
            beat_time,
            sample_time,
        } => execute_command(
            runtime,
            "clip warp-marker add",
            json!({
                "track": track,
                "clip": clip,
                "sample_time": sample_time,
                "beat_time": beat_time,
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_beat = require_non_negative_float(
                    "beat_time",
                    *beat_time,
                    "Use a non-negative --beat-time.",
                )?;
                let valid_sample = sample_time
                    .map(|st| {
                        require_non_negative_float(
                            "sample_time",
                            st,
                            "Use a non-negative --sample-time.",
                        )
                    })
                    .transpose()?;
                let mut wire = Map::new();
                wire.insert("track".into(), json!(valid_track));
                wire.insert("clip".into(), json!(valid_clip));
                wire.insert("beat_time".into(), json!(valid_beat));
                if let Some(st) = valid_sample {
                    wire.insert("sample_time".into(), json!(st));
                }
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_warp_marker_add",
                    Value::Object(wire),
                )?)
            },
        ),
        PropsCmd::WarpMarkerMove {
            track,
            clip,
            beat_time,
            distance,
        } => execute_command(
            runtime,
            "clip warp-marker move",
            json!({
                "track": track,
                "clip": clip,
                "beat_time": beat_time,
                "distance": distance,
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_beat = require_non_negative_float(
                    "beat_time",
                    *beat_time,
                    "Use a non-negative --beat-time.",
                )?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_warp_marker_move",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "beat_time": valid_beat,
                        "distance": distance,
                    }),
                )?)
            },
        ),
        PropsCmd::WarpMarkerRemove {
            track,
            clip,
            beat_time,
        } => execute_command(
            runtime,
            "clip warp-marker remove",
            json!({ "track": track, "clip": clip, "beat_time": beat_time }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_beat = require_non_negative_float(
                    "beat_time",
                    *beat_time,
                    "Use a non-negative --beat-time.",
                )?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_warp_marker_remove",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "beat_time": valid_beat,
                    }),
                )?)
            },
        ),
        PropsCmd::GainSet { track, clip, db } => execute_command(
            runtime,
            "clip gain set",
            json!({ "track": track, "clip": clip, "db": db }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_gain_set",
                    json!({ "track": valid_track, "clip": valid_clip, "db": db }),
                )?)
            },
        ),
        PropsCmd::TransposeSet {
            track,
            clip,
            semitones,
        } => execute_command(
            runtime,
            "clip transpose set",
            json!({ "track": track, "clip": clip, "semitones": semitones }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_transpose_set",
                    json!({ "track": valid_track, "clip": valid_clip, "semitones": semitones }),
                )?)
            },
        ),
        PropsCmd::FileReplace {
            track,
            clip,
            audio_path,
        } => execute_command(
            runtime,
            "clip file replace",
            json!({ "track": track, "clip": clip, "audio_path": audio_path }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_path = require_absolute_path(
                    "audio_path",
                    audio_path,
                    "Pass an absolute path to --audio-path.",
                )?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_file_replace",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "audio_path": valid_path,
                    }),
                )?)
            },
        ),
        PropsCmd::FilePathGet { track, clip } => run_track_clip(
            runtime,
            "clip file path get",
            "clip_file_path_get",
            *track,
            *clip,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_props_loop_marker_warp_gain_transpose_file() {
        assert!(matches!(
            parse(&words("props get 0 0")),
            Some(PropsCmd::PropsGet { track: 0, clip: 0 })
        ));
        assert!(matches!(
            parse(&words("loop set 0 0 --start 0 --end 16 --enabled true")),
            Some(PropsCmd::LoopSet {
                track: 0,
                clip: 0,
                start,
                end,
                enabled,
            }) if start == 0.0 && end == 16.0 && enabled == "true"
        ));
        assert!(matches!(
            parse(&words("warp set 0 0 --enabled true --mode complex-pro")),
            Some(PropsCmd::WarpSet {
                track: 0,
                clip: 0,
                mode: Some(m),
                ..
            }) if m == "complex-pro"
        ));
        assert!(matches!(
            parse(&words(
                "warp conform 0 0 --source-bpm 174 --target-bpm 168 --profile full-mix --verify"
            )),
            Some(PropsCmd::WarpConform {
                track: 0,
                clip: 0,
                verify: true,
                force_large_stretch: false,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("warp-marker move 0 0 --beat-time 33.0 --distance -0.5")),
            Some(PropsCmd::WarpMarkerMove { distance, .. }) if distance == -0.5
        ));
        assert!(matches!(
            parse(&words("gain set 0 0 --db -3.0")),
            Some(PropsCmd::GainSet { db, .. }) if db == -3.0
        ));
        assert!(matches!(
            parse(&words("transpose set 0 0 --semitones -2")),
            Some(PropsCmd::TransposeSet { semitones: -2, .. })
        ));
        assert!(matches!(
            parse(&words("file path get 0 0")),
            Some(PropsCmd::FilePathGet { track: 0, clip: 0 })
        ));
        for line in [
            "props get --help",
            "loop set 0 0 --start 0",
            "warp conform 0 0 --source-bpm 120",
            "file path set 0 0",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
