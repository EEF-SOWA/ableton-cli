//! `clip cut-to-drum-rack` command logic, matching `commands/clip/_clip_root_commands.py`
//! and `commands/clip/_parsers.py`.

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remote::{call, require_non_empty_string, require_non_negative};

use super::transient::{
    analyze_transients, require_pcm_wav_path, validate_bpm, validate_max_slices,
};

#[derive(Debug)]
pub struct CutToDrumRackCmd {
    pub source_track: Option<i64>,
    pub source_clip: Option<i64>,
    pub source: Option<String>,
    pub source_file: Option<String>,
    pub target_track: Option<i64>,
    pub grid: Option<String>,
    pub slice_count: Option<i64>,
    pub transient: bool,
    pub bpm: Option<f64>,
    pub max_slices: i64,
    pub start_pad: i64,
    pub create_trigger_clip: bool,
    pub trigger_clip_slot: Option<i64>,
}

fn resolve_source_target(target: &str) -> Result<(Option<String>, Option<String>), Stop> {
    let parsed = require_non_empty_string("source", target, "Pass a non-empty source.")?;
    let first_colon = parsed.find(':');
    let first_slash = parsed.find('/');
    if let Some(colon) = first_colon
        && first_slash.is_none_or(|slash| colon < slash)
    {
        return Ok((Some(parsed), None));
    }
    if first_slash.is_some() {
        return Ok((None, Some(parsed)));
    }
    if first_colon.is_some() {
        return Ok((Some(parsed), None));
    }
    Err(AppError::invalid_argument(
        format!(
            "source must include '/' (path) or ':' (uri), got {}",
            pystr::repr_str(&parsed)
        ),
        "Use a browser URI/path like sounds/Loop.wav or clip:loop.",
    )
    .into())
}

struct CutSource {
    track: Option<i64>,
    clip: Option<i64>,
    uri: Option<String>,
    path: Option<String>,
}

fn parse_cut_source(
    source_track: Option<i64>,
    source_clip: Option<i64>,
    source: Option<&str>,
) -> Result<CutSource, Stop> {
    let has_session = source_track.is_some() || source_clip.is_some();
    let has_browser = source.is_some();

    if has_session && has_browser {
        return Err(AppError::invalid_argument(
            "--source-track/--source-clip and --source are mutually exclusive",
            "Use either session clip source or browser source.",
        )
        .into());
    }

    if let Some(raw_source) = source {
        let parsed_source = require_non_empty_string(
            "source",
            raw_source,
            "Pass a browser URI/path like sounds/Loop.wav or clip:loop.",
        )?;
        let (uri, path) = resolve_source_target(&parsed_source)?;
        return Ok(CutSource {
            track: None,
            clip: None,
            uri,
            path,
        });
    }

    if !has_session {
        return Err(AppError::invalid_argument(
            "Either --source-track/--source-clip or --source must be provided",
            "Use session clip source or browser source.",
        )
        .into());
    }
    let (Some(st), Some(sc)) = (source_track, source_clip) else {
        return Err(AppError::invalid_argument(
            "--source-track and --source-clip must be provided together",
            "Provide both --source-track and --source-clip for session clip source.",
        )
        .into());
    };
    let valid_track = require_non_negative(
        "source_track",
        st,
        "Use a valid source track index from 'ableton-cli tracks list'.",
    )?;
    let valid_clip =
        require_non_negative("source_clip", sc, "Use a valid source clip slot index.")?;
    Ok(CutSource {
        track: Some(valid_track),
        clip: Some(valid_clip),
        uri: None,
        path: None,
    })
}

fn parse_slice_spec(
    grid: Option<&str>,
    slice_count: Option<i64>,
) -> Result<(Option<String>, Option<i64>), Stop> {
    if grid.is_none() && slice_count.is_none() {
        return Err(AppError::invalid_argument(
            "Either --grid or --slice-count must be provided",
            "Choose one slicing mode with --grid or --slice-count.",
        )
        .into());
    }
    if grid.is_some() && slice_count.is_some() {
        return Err(AppError::invalid_argument(
            "--grid and --slice-count are mutually exclusive",
            "Use either --grid or --slice-count.",
        )
        .into());
    }
    if let Some(raw_grid) = grid {
        let valid_grid =
            require_non_empty_string("grid", raw_grid, "Use a grid like 1/16 or 0.25.")?;
        return Ok((Some(valid_grid), None));
    }
    let count = slice_count.expect("checked is_some");
    if count <= 0 {
        return Err(AppError::invalid_argument(
            format!("slice_count must be > 0, got {count}"),
            "Use a positive --slice-count.",
        )
        .into());
    }
    Ok((None, Some(count)))
}

fn resolve_transient_bpm(client: &mut AbletonClient, bpm: Option<f64>) -> Result<f64, Stop> {
    if let Some(value) = bpm {
        return validate_bpm(value);
    }
    let song_info = call(client, "song_info", json!({}))?;
    let tempo = song_info
        .get("tempo")
        .filter(|v| !v.is_boolean())
        .and_then(Value::as_f64);
    let Some(tempo_val) = tempo else {
        return Err(AppError::invalid_argument(
            "song_info did not return a numeric tempo",
            "Pass --bpm explicitly for transient slicing.",
        )
        .into());
    };
    validate_bpm(tempo_val)
}

#[expect(
    clippy::too_many_arguments,
    reason = "mirrors client.clip_cut_to_drum_rack"
)]
fn call_cut_to_drum_rack(
    client: &mut AbletonClient,
    source_track: Option<i64>,
    source_clip: Option<i64>,
    source_uri: Option<&str>,
    source_path: Option<&str>,
    source_file: Option<&str>,
    source_file_duration_beats: Option<f64>,
    target_track: Option<i64>,
    grid: Option<&str>,
    slice_count: Option<i64>,
    slice_ranges: Option<&[Value]>,
    start_pad: i64,
    create_trigger_clip: bool,
    trigger_clip_slot: Option<i64>,
) -> Result<Map<String, Value>, Stop> {
    let mut args = Map::new();
    args.insert("start_pad".into(), json!(start_pad));
    args.insert("create_trigger_clip".into(), json!(create_trigger_clip));
    if let Some(v) = source_track {
        args.insert("source_track".into(), json!(v));
    }
    if let Some(v) = source_clip {
        args.insert("source_clip".into(), json!(v));
    }
    if let Some(v) = source_uri {
        args.insert("source_uri".into(), json!(v));
    }
    if let Some(v) = source_path {
        args.insert("source_path".into(), json!(v));
    }
    if let Some(v) = source_file {
        args.insert("source_file".into(), json!(v));
    }
    if let Some(v) = source_file_duration_beats {
        args.insert("source_file_duration_beats".into(), json!(v));
    }
    if let Some(v) = target_track {
        args.insert("target_track".into(), json!(v));
    }
    if let Some(v) = grid {
        args.insert("grid".into(), json!(v));
    }
    if let Some(v) = slice_count {
        args.insert("slice_count".into(), json!(v));
    }
    if let Some(v) = slice_ranges {
        args.insert("slice_ranges".into(), Value::Array(v.to_vec()));
    }
    if let Some(v) = trigger_clip_slot {
        args.insert("trigger_clip_slot".into(), json!(v));
    }
    call(client, "clip_cut_to_drum_rack", Value::Object(args))
}

pub fn run(cmd: &CutToDrumRackCmd, mut client: AbletonClient) -> Result<Map<String, Value>, Stop> {
    let valid_target_track = cmd
        .target_track
        .map(|t| {
            require_non_negative(
                "target_track",
                t,
                "Use a valid target track index from 'ableton-cli tracks list'.",
            )
        })
        .transpose()?;
    let valid_start_pad = require_non_negative(
        "start_pad",
        cmd.start_pad,
        "Use a non-negative --start-pad value.",
    )?;
    let mut valid_trigger_clip_slot = cmd
        .trigger_clip_slot
        .map(|slot| {
            require_non_negative(
                "trigger_clip_slot",
                slot,
                "Use a non-negative --trigger-clip-slot value.",
            )
        })
        .transpose()?;
    if !cmd.create_trigger_clip && valid_trigger_clip_slot.is_some() {
        return Err(AppError::invalid_argument(
            "--trigger-clip-slot requires --create-trigger-clip",
            "Use --create-trigger-clip with --trigger-clip-slot.",
        )
        .into());
    }
    if cmd.create_trigger_clip && valid_trigger_clip_slot.is_none() {
        valid_trigger_clip_slot = Some(0);
    }

    if cmd.transient {
        let Some(ref raw_source_file) = cmd.source_file else {
            return Err(AppError::invalid_argument(
                "--transient requires --source-file",
                "Use --source-file with --transient slicing.",
            )
            .into());
        };
        if cmd.source.is_some() || cmd.source_track.is_some() || cmd.source_clip.is_some() {
            return Err(AppError::invalid_argument(
                "--source-file is mutually exclusive with session/browser sources",
                "Use only --source-file for transient slicing.",
            )
            .into());
        }
        if cmd.grid.is_some() || cmd.slice_count.is_some() {
            return Err(AppError::invalid_argument(
                "--transient is mutually exclusive with --grid/--slice-count",
                "Transient slicing derives slice ranges from detected onsets.",
            )
            .into());
        }

        let valid_source_file = require_pcm_wav_path(raw_source_file)?;
        let valid_max_slices = validate_max_slices(cmd.max_slices)?;
        let valid_bpm = resolve_transient_bpm(&mut client, cmd.bpm)?;
        let analysis = analyze_transients(
            &valid_source_file.to_string_lossy(),
            valid_bpm,
            valid_max_slices,
        )?;
        let source_file_path = analysis
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(crate::remote::internal_error)?
            .to_string();
        let duration_beats = analysis
            .get("duration_beats")
            .and_then(Value::as_f64)
            .ok_or_else(crate::remote::internal_error)?;
        let raw_ranges = analysis
            .get("slice_ranges")
            .and_then(Value::as_array)
            .ok_or_else(crate::remote::internal_error)?;
        let slice_ranges: Vec<Value> = raw_ranges
            .iter()
            .map(|item| {
                json!({
                    "slice_start": item["slice_start"],
                    "slice_end": item["slice_end"],
                })
            })
            .collect();

        let remote_result = call_cut_to_drum_rack(
            &mut client,
            None,
            None,
            None,
            None,
            Some(&source_file_path),
            Some(duration_beats),
            valid_target_track,
            None,
            None,
            Some(&slice_ranges),
            valid_start_pad,
            cmd.create_trigger_clip,
            valid_trigger_clip_slot,
        )?;

        let mut merged = remote_result.clone();
        merged.insert(
            "source_mode".into(),
            remote_result
                .get("source_mode")
                .cloned()
                .unwrap_or_else(|| json!("file")),
        );
        merged.insert("source_file".into(), json!(source_file_path));
        merged.insert("bpm".into(), json!(valid_bpm));
        merged.insert("duration_beats".into(), json!(duration_beats));
        merged.insert(
            "slice_count".into(),
            remote_result
                .get("slice_count")
                .cloned()
                .unwrap_or_else(|| json!(slice_ranges.len())),
        );
        merged.insert(
            "transient_analysis".into(),
            json!({
                "analysis_version": analysis["analysis_version"],
                "confidence": analysis["confidence"],
                "warnings": analysis["warnings"],
            }),
        );
        return Ok(merged);
    }

    if cmd.source_file.is_some() {
        return Err(AppError::invalid_argument(
            "--source-file requires --transient",
            "Use --source-file with --transient slicing.",
        )
        .into());
    }

    let cut_source = parse_cut_source(cmd.source_track, cmd.source_clip, cmd.source.as_deref())?;
    let (valid_grid, valid_slice_count) = parse_slice_spec(cmd.grid.as_deref(), cmd.slice_count)?;

    call_cut_to_drum_rack(
        &mut client,
        cut_source.track,
        cut_source.clip,
        cut_source.uri.as_deref(),
        cut_source.path.as_deref(),
        None,
        None,
        valid_target_track,
        valid_grid.as_deref(),
        valid_slice_count,
        None,
        valid_start_pad,
        cmd.create_trigger_clip,
        valid_trigger_clip_slot,
    )
}
