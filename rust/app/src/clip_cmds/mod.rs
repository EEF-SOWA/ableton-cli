//! The `clip` command group, as in `commands/clip/*.py`.

pub mod envelope;
pub mod notes;
pub mod props;

use std::collections::BTreeSet;
use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::notes::require_positive_float;
use crate::pystr::{self, IntParse};
use crate::remote::{
    call, executed, parse_bool_arg, parse_int_arg, parse_signed_float_arg,
    require_non_empty_string, require_non_negative,
};
use crate::runtime::{Runtime, execute_command};

const TRACK_HINT: &str = "Use a valid track index from 'ableton-cli tracks list'.";
const CLIP_HINT: &str = "Use a valid clip slot index.";
const MAX_COLOR: i64 = 0xFF_FFFF;

pub enum Clip {
    Create {
        track: i64,
        clip: i64,
        length: f64,
    },
    Fire {
        track: i64,
        clip: i64,
    },
    Stop {
        track: i64,
        clip: i64,
    },
    Delete {
        track: i64,
        clip: i64,
    },
    Duplicate {
        track: i64,
        src_clip: i64,
        dst_clip: Option<i64>,
        to: Option<String>,
    },
    DuplicateMany {
        track: i64,
        src_clip: i64,
        to: String,
    },
    PlacePattern {
        track: i64,
        clip: i64,
        scenes: String,
    },
    CutToDrumRack(crate::audio_engine::cut_to_drum_rack::CutToDrumRackCmd),
    ActiveGet {
        track: i64,
        clip: i64,
    },
    ActiveSet {
        track: i64,
        clip: i64,
        value: bool,
    },
    ColorGet {
        track: i64,
        clip: i64,
    },
    ColorSet {
        track: i64,
        clip: i64,
        color: i64,
    },
    NameSet {
        track: i64,
        clip: i64,
        name: String,
    },
    NameSetMany {
        track: i64,
        map: String,
    },
    GrooveGet {
        track: i64,
        clip: i64,
    },
    GrooveSet {
        track: i64,
        clip: i64,
        target: String,
    },
    GrooveAmountSet {
        track: i64,
        clip: i64,
        value: f64,
    },
    GrooveClear {
        track: i64,
        clip: i64,
    },
    Props(props::PropsCmd),
    Notes(notes::NotesCmd),
    Envelope(envelope::EnvelopeCmd),
    Theory(crate::clip_theory::cmds::ClipTheoryCmd),
}

pub(crate) fn split_flag(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

pub(crate) fn take_val<'a>(
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<&'a str> {
    match inline {
        Some(value) => Some(value),
        None => iter.next().map(String::as_str),
    }
}

pub(crate) fn parse_pos_args(args: &[String], expected: usize) -> Option<Vec<String>> {
    let mut positionals = Vec::new();
    let mut after_double_dash = false;
    for token in args {
        if after_double_dash {
            positionals.push(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        if token.starts_with('-') && token != "-" {
            return None;
        }
        positionals.push(token.clone());
    }
    (positionals.len() == expected).then_some(positionals)
}

pub(crate) fn parse_track_clip_pos(args: &[String]) -> Option<(i64, i64)> {
    let pos = parse_pos_args(args, 2)?;
    let allow_neg = args.iter().any(|t| t == "--");
    let track = parse_int_arg(&pos[0], allow_neg)?;
    let clip = parse_int_arg(&pos[1], allow_neg)?;
    Some((track, clip))
}

/// Parses intermixed options and `expected` positionals, calling `on_option` for each flag.
/// Positionals before `--` cannot start with `-` (except `"-"`).
pub(crate) fn parse_mixed_args<'a>(
    args: &'a [String],
    expected_positionals: usize,
    mut on_option: impl FnMut(&str, Option<&'a str>, &mut std::slice::Iter<'a, String>) -> Option<()>,
) -> Option<Vec<(String, bool)>> {
    let mut positionals = Vec::new();
    let mut after_double_dash = false;
    let mut iter = args.iter();

    while let Some(token) = iter.next() {
        if after_double_dash {
            positionals.push((token.clone(), true));
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        if !token.starts_with('-') || token == "-" {
            positionals.push((token.clone(), false));
            continue;
        }
        let (name, inline) = split_flag(token);
        on_option(name, inline, &mut iter)?;
    }

    (positionals.len() == expected_positionals).then_some(positionals)
}

pub(crate) fn parse_track_clip_from_pos(pos: &[(String, bool)]) -> Option<(i64, i64)> {
    let track = parse_int_arg(&pos[0].0, pos[0].1)?;
    let clip = parse_int_arg(&pos[1].0, pos[1].1)?;
    Some((track, clip))
}

pub(crate) fn validate_track(track: i64) -> Result<i64, Stop> {
    require_non_negative("track", track, TRACK_HINT)
}

pub(crate) fn validate_clip(clip: i64, name: &str, hint: &str) -> Result<i64, Stop> {
    require_non_negative(name, clip, hint)
}

pub(crate) fn validate_track_and_clip(track: i64, clip: i64) -> Result<(i64, i64), Stop> {
    let valid_track = validate_track(track)?;
    let valid_clip = validate_clip(clip, "clip", CLIP_HINT)?;
    Ok((valid_track, valid_clip))
}

pub(crate) fn require_int_in_range(
    name: &str,
    value: i64,
    minimum: i64,
    maximum: i64,
    hint: &str,
) -> Result<i64, Stop> {
    if value < minimum || value > maximum {
        return Err(AppError::invalid_argument(
            format!("{name} must be between {minimum} and {maximum}, got {value}"),
            hint,
        )
        .into());
    }
    Ok(value)
}

pub(crate) fn repr_arg(value: &str) -> Result<String, Stop> {
    pystr::repr_ascii(value).ok_or(Stop::Fallback)
}

fn parse_create(rest: &[String]) -> Option<Clip> {
    let mut length: Option<f64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if name != "--length" || length.is_some() {
            return None;
        }
        length = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
        Some(())
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(Clip::Create {
        track,
        clip,
        length: length.unwrap_or(4.0),
    })
}

fn parse_duplicate(rest: &[String]) -> Option<Clip> {
    let mut to: Option<String> = None;
    let mut positionals = Vec::new();
    let mut after_double_dash = false;
    let mut iter = rest.iter();

    while let Some(token) = iter.next() {
        if after_double_dash {
            positionals.push((token.clone(), true));
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        if !token.starts_with('-') || token == "-" {
            positionals.push((token.clone(), false));
            continue;
        }
        let (name, inline) = split_flag(token);
        if name != "--to" || to.is_some() {
            return None;
        }
        to = Some(take_val(inline, &mut iter)?.to_string());
    }

    if !(2..=3).contains(&positionals.len()) {
        return None;
    }
    let track = parse_int_arg(&positionals[0].0, positionals[0].1)?;
    let src_clip = parse_int_arg(&positionals[1].0, positionals[1].1)?;
    let dst_clip = match positionals.get(2) {
        Some((raw, allow_neg)) => Some(parse_int_arg(raw, *allow_neg)?),
        None => None,
    };
    Some(Clip::Duplicate {
        track,
        src_clip,
        dst_clip,
        to,
    })
}

fn parse_duplicate_many(rest: &[String]) -> Option<Clip> {
    let mut to: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if name != "--to" || to.is_some() {
            return None;
        }
        to = Some(take_val(inline, iter)?.to_string());
        Some(())
    })?;
    let (track, src_clip) = parse_track_clip_from_pos(&pos)?;
    Some(Clip::DuplicateMany {
        track,
        src_clip,
        to: to?,
    })
}

fn parse_place_pattern(rest: &[String]) -> Option<Clip> {
    let mut clip: Option<i64> = None;
    let mut scenes: Option<String> = None;
    let pos = parse_mixed_args(rest, 1, |name, inline, iter| match name {
        "--clip" if clip.is_none() => {
            clip = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--scenes" if scenes.is_none() => {
            scenes = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let track = parse_int_arg(&pos[0].0, pos[0].1)?;
    Some(Clip::PlacePattern {
        track,
        clip: clip?,
        scenes: scenes?,
    })
}

fn parse_name_set_many(rest: &[String]) -> Option<Clip> {
    let mut map: Option<String> = None;
    let pos = parse_mixed_args(rest, 1, |name, inline, iter| {
        if name != "--map" || map.is_some() {
            return None;
        }
        map = Some(take_val(inline, iter)?.to_string());
        Some(())
    })?;
    let track = parse_int_arg(&pos[0].0, pos[0].1)?;
    Some(Clip::NameSetMany { track, map: map? })
}

pub fn parse(args: &[String]) -> Option<Clip> {
    let (head, tail) = args.split_first()?;
    match head.as_str() {
        "create" => parse_create(tail),
        "fire" => {
            let (track, clip) = parse_track_clip_pos(tail)?;
            Some(Clip::Fire { track, clip })
        }
        "stop" => {
            let (track, clip) = parse_track_clip_pos(tail)?;
            Some(Clip::Stop { track, clip })
        }
        "delete" => {
            let (track, clip) = parse_track_clip_pos(tail)?;
            Some(Clip::Delete { track, clip })
        }
        "duplicate" => parse_duplicate(tail),
        "duplicate-many" => parse_duplicate_many(tail),
        "place-pattern" => parse_place_pattern(tail),
        "cut-to-drum-rack" => {
            crate::audio_engine::cmds::parse_cut_to_drum_rack(tail).map(Clip::CutToDrumRack)
        }
        "active" => match tail.split_first()? {
            (sub, rest) if sub == "get" => {
                let (track, clip) = parse_track_clip_pos(rest)?;
                Some(Clip::ActiveGet { track, clip })
            }
            (sub, rest) if sub == "set" => {
                let pos = parse_pos_args(rest, 3)?;
                let allow_neg = rest.iter().any(|t| t == "--");
                let track = parse_int_arg(&pos[0], allow_neg)?;
                let clip = parse_int_arg(&pos[1], allow_neg)?;
                let value = parse_bool_arg(&pos[2])?;
                Some(Clip::ActiveSet { track, clip, value })
            }
            _ => None,
        },
        "color" => match tail.split_first()? {
            (sub, rest) if sub == "get" => {
                let (track, clip) = parse_track_clip_pos(rest)?;
                Some(Clip::ColorGet { track, clip })
            }
            (sub, rest) if sub == "set" => {
                let pos = parse_pos_args(rest, 3)?;
                let allow_neg = rest.iter().any(|t| t == "--");
                let track = parse_int_arg(&pos[0], allow_neg)?;
                let clip = parse_int_arg(&pos[1], allow_neg)?;
                let color = parse_int_arg(&pos[2], allow_neg)?;
                Some(Clip::ColorSet { track, clip, color })
            }
            _ => None,
        },
        "name" => match tail.split_first()? {
            (sub, rest) if sub == "set" => {
                let pos = parse_pos_args(rest, 3)?;
                let allow_neg = rest.iter().any(|t| t == "--");
                let track = parse_int_arg(&pos[0], allow_neg)?;
                let clip = parse_int_arg(&pos[1], allow_neg)?;
                Some(Clip::NameSet {
                    track,
                    clip,
                    name: pos[2].clone(),
                })
            }
            (sub, rest) if sub == "set-many" => parse_name_set_many(rest),
            _ => None,
        },
        "groove" => match tail.split_first()? {
            (sub, rest) if sub == "get" => {
                let (track, clip) = parse_track_clip_pos(rest)?;
                Some(Clip::GrooveGet { track, clip })
            }
            (sub, rest) if sub == "set" => {
                let pos = parse_pos_args(rest, 3)?;
                let allow_neg = rest.iter().any(|t| t == "--");
                let track = parse_int_arg(&pos[0], allow_neg)?;
                let clip = parse_int_arg(&pos[1], allow_neg)?;
                Some(Clip::GrooveSet {
                    track,
                    clip,
                    target: pos[2].clone(),
                })
            }
            (sub, rest) if sub == "clear" => {
                let (track, clip) = parse_track_clip_pos(rest)?;
                Some(Clip::GrooveClear { track, clip })
            }
            (sub, rest) if sub == "amount" => match rest.split_first()? {
                (act, rest2) if act == "set" => {
                    let pos = parse_pos_args(rest2, 3)?;
                    let allow_neg = rest2.iter().any(|t| t == "--");
                    let track = parse_int_arg(&pos[0], allow_neg)?;
                    let clip = parse_int_arg(&pos[1], allow_neg)?;
                    let value = if allow_neg {
                        parse_signed_float_arg(&pos[2])?
                    } else {
                        crate::remote::parse_float_arg(&pos[2])?
                    };
                    Some(Clip::GrooveAmountSet { track, clip, value })
                }
                _ => None,
            },
            _ => None,
        },
        "notes" => notes::parse(tail).map(Clip::Notes),
        "envelope" => envelope::parse(tail).map(Clip::Envelope),
        "chords" => match tail.split_first()? {
            (sub, rest) if sub == "set" => {
                crate::clip_theory::cmds::parse_chords_set(rest).map(Clip::Theory)
            }
            _ => None,
        },
        "melody" => match tail.split_first()? {
            (sub, rest) if sub == "set" => {
                crate::clip_theory::cmds::parse_melody_set(rest).map(Clip::Theory)
            }
            _ => None,
        },
        _ => props::parse(args).map(Clip::Props),
    }
}

fn append_destination_index(
    src_clip: i64,
    value: i64,
    seen: &mut BTreeSet<i64>,
    destinations: &mut Vec<i64>,
    source_label: &str,
) -> Result<(), Stop> {
    if value < 0 {
        return Err(AppError::invalid_argument(
            format!("Destination clip index must be >= 0, got {value}"),
            "Use non-negative destination clip indexes.",
        )
        .into());
    }
    if value == src_clip {
        return Err(AppError::invalid_argument(
            format!("Destination clip index must differ from src_clip ({src_clip})"),
            "Use destination indexes that are not the source clip.",
        )
        .into());
    }
    if !seen.insert(value) {
        return Err(AppError::invalid_argument(
            format!("Duplicate destination clip index in {source_label}: {value}"),
            "Remove duplicated destination indexes.",
        )
        .into());
    }
    destinations.push(value);
    Ok(())
}

fn parse_duplicate_destinations(
    src_clip: i64,
    dst_clip: Option<i64>,
    to: Option<&str>,
) -> Result<(Option<i64>, Option<Vec<i64>>), Stop> {
    if dst_clip.is_none() && to.is_none() {
        return Err(AppError::invalid_argument(
            "Either dst_clip or --to must be provided",
            "Provide one destination clip slot or --to 2,4,5.",
        )
        .into());
    }
    if dst_clip.is_some() && to.is_some() {
        return Err(AppError::invalid_argument(
            "dst_clip and --to are mutually exclusive",
            "Use either a single dst_clip argument or --to for multiple destinations.",
        )
        .into());
    }
    if let Some(dst) = dst_clip {
        let normalized =
            require_non_negative("dst_clip", dst, "Use a valid destination clip slot index.")?;
        if normalized == src_clip {
            return Err(AppError::invalid_argument(
                format!("Destination clip index must differ from src_clip ({src_clip})"),
                "Use a destination index that is not the source clip.",
            )
            .into());
        }
        return Ok((Some(normalized), None));
    }

    let raw_to = to.expect("checked is_some");
    let parsed =
        require_non_empty_string("to", raw_to, "Use comma-separated clip slots like 2,4,5.")?;
    let mut destinations = Vec::new();
    let mut seen = BTreeSet::new();
    for raw_value in parsed.split(',') {
        let token = pystr::strip(raw_value);
        if token.is_empty() {
            continue;
        }
        let value = match pystr::parse_int(token) {
            IntParse::Value(v) => v,
            IntParse::Invalid => {
                let shown = repr_arg(token)?;
                return Err(AppError::invalid_argument(
                    format!("Invalid destination clip index in --to: {shown}"),
                    "Use comma-separated non-negative integers like 2,4,5.",
                )
                .into());
            }
            IntParse::Unsupported => return Err(Stop::Fallback),
        };
        append_destination_index(src_clip, value, &mut seen, &mut destinations, "--to")?;
    }
    if destinations.is_empty() {
        return Err(AppError::invalid_argument(
            "--to must include at least one destination clip index",
            "Use comma-separated indexes like --to 2,4,5.",
        )
        .into());
    }
    Ok((None, Some(destinations)))
}

fn is_ascii_digits(s: &str) -> Result<bool, Stop> {
    if s.is_empty() {
        return Ok(false);
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(true);
    }
    if !s.is_ascii() && s.chars().all(char::is_numeric) {
        return Err(Stop::Fallback);
    }
    Ok(false)
}

fn parse_scene_token_as_range(token: &str) -> Result<Option<(i64, i64)>, Stop> {
    let Some((start_raw, end_raw)) = token.split_once('-') else {
        return Ok(None);
    };
    let start_text = pystr::strip(start_raw);
    let end_text = pystr::strip(end_raw);
    if !is_ascii_digits(start_text)? || !is_ascii_digits(end_text)? {
        return Ok(None);
    }
    let start: i64 = start_text.parse().map_err(|_| Stop::Fallback)?;
    let end: i64 = end_text.parse().map_err(|_| Stop::Fallback)?;
    if end < start {
        let shown = repr_arg(token)?;
        return Err(AppError::invalid_argument(
            format!("Scene range must be ascending, got {shown}"),
            "Use scene ranges like 2-6.",
        )
        .into());
    }
    if end - start > 100_000 {
        return Err(Stop::Fallback);
    }
    Ok(Some((start, end)))
}

fn extract_scene_index_by_name(
    scenes_payload: &Map<String, Value>,
    name: &str,
) -> Result<i64, Stop> {
    let Some(Value::Array(raw_scenes)) = scenes_payload.get("scenes") else {
        return Err(AppError::invalid_argument(
            "scenes list response is invalid",
            "Retry after confirming Ableton scenes are available.",
        )
        .into());
    };
    let normalized_name = pystr::casefold(name);
    let mut matches = Vec::new();
    for raw_scene in raw_scenes {
        let Some(obj) = raw_scene.as_object() else {
            continue;
        };
        let Some(raw_index) = obj
            .get("index")
            .filter(|v| !v.is_boolean())
            .and_then(Value::as_i64)
        else {
            continue;
        };
        if raw_index < 0 {
            continue;
        }
        let Some(raw_scene_name) = obj.get("name").and_then(Value::as_str) else {
            continue;
        };
        if pystr::casefold(pystr::strip(raw_scene_name)) == normalized_name {
            matches.push(raw_index);
        }
    }
    if matches.is_empty() {
        let shown = repr_arg(name)?;
        return Err(AppError::invalid_argument(
            format!("Unknown scene name in --scenes: {shown}"),
            "Use scene indexes/ranges or existing scene names from 'ableton-cli scenes list'.",
        )
        .into());
    }
    if matches.len() > 1 {
        let shown = repr_arg(name)?;
        return Err(AppError::invalid_argument(
            format!("Scene name is ambiguous in --scenes: {shown}"),
            "Use numeric scene indexes for duplicated scene names.",
        )
        .into());
    }
    Ok(matches[0])
}

fn parse_place_pattern_destinations(
    src_clip: i64,
    scenes: &str,
    client: &mut crate::client::AbletonClient,
) -> Result<Vec<i64>, Stop> {
    let parsed = require_non_empty_string(
        "scenes",
        scenes,
        "Use scene selectors like 2,4,6 or 2-6 or Intro,Drop.",
    )?;
    let mut selectors = Vec::new();
    for raw in parsed.split(',') {
        let token = pystr::strip(raw);
        if token.is_empty() {
            return Err(AppError::invalid_argument(
                "--scenes contains an empty selector",
                "Use comma-separated selectors like 2,4 or Intro,Drop.",
            )
            .into());
        }
        selectors.push(token);
    }

    let mut destinations = Vec::new();
    let mut seen = BTreeSet::new();
    let mut scenes_payload: Option<Map<String, Value>> = None;

    for selector in selectors {
        let indexes: Vec<i64> = if let Some((start, end)) = parse_scene_token_as_range(selector)? {
            (start..=end).collect()
        } else if is_ascii_digits(selector)? {
            vec![selector.parse().map_err(|_| Stop::Fallback)?]
        } else {
            if scenes_payload.is_none() {
                scenes_payload = Some(call(client, "scenes_list", json!({}))?);
            }
            let payload = scenes_payload.as_ref().expect("just loaded");
            vec![extract_scene_index_by_name(payload, selector)?]
        };

        for value in indexes {
            append_destination_index(src_clip, value, &mut seen, &mut destinations, "--scenes")?;
        }
    }

    if destinations.is_empty() {
        return Err(AppError::invalid_argument(
            "--scenes must include at least one destination",
            "Use scene selectors like 2,4 or Intro,Drop.",
        )
        .into());
    }
    Ok(destinations)
}

fn parse_clip_name_assignments(mapping: &str) -> Result<Vec<(i64, String)>, Stop> {
    let parsed =
        require_non_empty_string("map", mapping, "Use clip:name pairs like 1:Main,2:Var.")?;
    let mut tokens = Vec::new();
    for raw in parsed.split(',') {
        let token = pystr::strip(raw);
        if token.is_empty() {
            return Err(AppError::invalid_argument(
                "--map contains an empty assignment",
                "Use clip:name pairs like 1:Main,2:Var.",
            )
            .into());
        }
        tokens.push(token);
    }

    let mut assignments = Vec::with_capacity(tokens.len());
    let mut seen = BTreeSet::new();
    for token in tokens {
        let Some((clip_token, name_token)) = token.split_once(':') else {
            let shown = repr_arg(token)?;
            return Err(AppError::invalid_argument(
                format!("Invalid clip:name pair in --map: {shown}"),
                "Use clip:name pairs like 1:Main,2:Var.",
            )
            .into());
        };
        let clip_raw = pystr::strip(clip_token);
        let clip = match pystr::parse_int(clip_raw) {
            IntParse::Value(v) => v,
            IntParse::Invalid => {
                let shown = repr_arg(clip_raw)?;
                return Err(AppError::invalid_argument(
                    format!("Invalid clip index in --map: {shown}"),
                    "Use non-negative clip indexes like 1:Main.",
                )
                .into());
            }
            IntParse::Unsupported => return Err(Stop::Fallback),
        };
        let valid_clip =
            require_non_negative("clip", clip, "Use non-negative clip indexes in --map.")?;
        if !seen.insert(valid_clip) {
            return Err(AppError::invalid_argument(
                format!("Duplicate clip index in --map: {valid_clip}"),
                "Assign each clip index once in --map.",
            )
            .into());
        }
        let name = require_non_empty_string(
            "name",
            name_token,
            "Use non-empty names in --map, e.g. 1:Main.",
        )?;
        assignments.push((valid_clip, name));
    }
    if assignments.is_empty() {
        return Err(AppError::invalid_argument(
            "--map must include at least one clip:name pair",
            "Use clip:name pairs like 1:Main,2:Var.",
        )
        .into());
    }
    Ok(assignments)
}

fn require_groove_target(target: &str) -> Result<String, Stop> {
    let parsed = require_non_empty_string("target", target, "Pass a groove target path or URI.")?;
    if parsed.contains('/') || parsed.contains(':') {
        return Ok(parsed);
    }
    let shown = repr_arg(&parsed)?;
    Err(AppError::invalid_argument(
        format!("target must include '/' (path) or ':' (uri), got {shown}"),
        "Use a path like grooves/Hip Hop Boom Bap 16ths 90 bpm.agr or groove URI.",
    )
    .into())
}

pub fn execute(command: &Clip, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        Clip::Create {
            track,
            clip,
            length,
        } => execute_command(
            runtime,
            "clip create",
            json!({ "track": track, "clip": clip, "length": length }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_length = require_positive_float(
                    "length",
                    *length,
                    "Use a positive clip length in beats.",
                )?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "create_clip",
                    json!({ "track": valid_track, "clip": valid_clip, "length": valid_length }),
                )?)
            },
        ),
        Clip::Fire { track, clip } => {
            run_track_clip(runtime, "clip fire", "fire_clip", *track, *clip)
        }
        Clip::Stop { track, clip } => {
            run_track_clip(runtime, "clip stop", "stop_clip", *track, *clip)
        }
        Clip::Delete { track, clip } => {
            run_track_clip(runtime, "clip delete", "clip_delete", *track, *clip)
        }
        Clip::Duplicate {
            track,
            src_clip,
            dst_clip,
            to,
        } => execute_command(
            runtime,
            "clip duplicate",
            json!({ "track": track, "src_clip": src_clip, "dst_clip": dst_clip, "to": to }),
            || {
                let valid_track = validate_track(*track)?;
                let valid_src_clip =
                    validate_clip(*src_clip, "src_clip", "Use a valid source clip slot index.")?;
                let (single_dst_clip, many_dst_clips) =
                    parse_duplicate_destinations(valid_src_clip, *dst_clip, to.as_deref())?;
                let mut wire = Map::new();
                wire.insert("track".into(), json!(valid_track));
                wire.insert("src_clip".into(), json!(valid_src_clip));
                if let Some(d) = single_dst_clip {
                    wire.insert("dst_clip".into(), json!(d));
                }
                if let Some(ds) = many_dst_clips {
                    wire.insert("dst_clips".into(), json!(ds));
                }
                let mut client = runtime.client()?;
                executed(call(&mut client, "clip_duplicate", Value::Object(wire))?)
            },
        ),
        Clip::DuplicateMany {
            track,
            src_clip,
            to,
        } => execute_command(
            runtime,
            "clip duplicate-many",
            json!({ "track": track, "src_clip": src_clip, "to": to }),
            || {
                let valid_track = validate_track(*track)?;
                let valid_src_clip =
                    validate_clip(*src_clip, "src_clip", "Use a valid source clip slot index.")?;
                let (_single, many_dst_clips) =
                    parse_duplicate_destinations(valid_src_clip, None, Some(to.as_str()))?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_duplicate",
                    json!({
                        "track": valid_track,
                        "src_clip": valid_src_clip,
                        "dst_clips": many_dst_clips.expect("to was Some"),
                    }),
                )?)
            },
        ),
        Clip::PlacePattern {
            track,
            clip,
            scenes,
        } => execute_command(
            runtime,
            "clip place-pattern",
            json!({ "track": track, "clip": clip, "scenes": scenes }),
            || {
                let valid_track = validate_track(*track)?;
                let src_clip = validate_clip(*clip, "clip", "Use a valid source clip slot index.")?;
                let mut client = runtime.client()?;
                let dst_clips = parse_place_pattern_destinations(src_clip, scenes, &mut client)?;
                executed(call(
                    &mut client,
                    "clip_duplicate",
                    json!({
                        "track": valid_track,
                        "src_clip": src_clip,
                        "dst_clips": dst_clips,
                    }),
                )?)
            },
        ),
        Clip::CutToDrumRack(cmd) => {
            crate::audio_engine::cmds::execute_cut_to_drum_rack(cmd, runtime)
        }
        Clip::ActiveGet { track, clip } => {
            run_track_clip(runtime, "clip active get", "clip_active_get", *track, *clip)
        }
        Clip::ActiveSet { track, clip, value } => execute_command(
            runtime,
            "clip active set",
            json!({ "track": track, "clip": clip, "value": value }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_active_set",
                    json!({ "track": valid_track, "clip": valid_clip, "value": value }),
                )?)
            },
        ),
        Clip::ColorGet { track, clip } => {
            run_track_clip(runtime, "clip color get", "clip_color_get", *track, *clip)
        }
        Clip::ColorSet { track, clip, color } => execute_command(
            runtime,
            "clip color set",
            json!({ "track": track, "clip": clip, "color": color }),
            || {
                if *color < 0 || *color > MAX_COLOR {
                    return Err(AppError::invalid_argument(
                        format!("color must be between 0 and {MAX_COLOR}, got {color}"),
                        "Pass a 24-bit RGB value such as 16711680 for red.",
                    )
                    .into());
                }
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_color_set",
                    json!({ "track": valid_track, "clip": valid_clip, "color": color }),
                )?)
            },
        ),
        Clip::NameSet { track, clip, name } => execute_command(
            runtime,
            "clip name set",
            json!({ "track": track, "clip": clip, "name": name }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_name =
                    require_non_empty_string("name", name, "Pass a non-empty clip name.")?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "set_clip_name",
                    json!({ "track": valid_track, "clip": valid_clip, "name": valid_name }),
                )?)
            },
        ),
        Clip::NameSetMany { track, map } => execute_command(
            runtime,
            "clip name set-many",
            json!({ "track": track, "map": map }),
            || {
                let valid_track = validate_track(*track)?;
                let assignments = parse_clip_name_assignments(map)?;
                let mut client = runtime.client()?;
                let mut updated = Vec::with_capacity(assignments.len());
                for (clip_index, clip_name) in assignments {
                    let res = call(
                        &mut client,
                        "set_clip_name",
                        json!({ "track": valid_track, "clip": clip_index, "name": clip_name }),
                    )?;
                    updated.push(Value::Object(res));
                }
                let mut out = Map::new();
                out.insert("track".into(), json!(valid_track));
                out.insert("updated_count".into(), json!(updated.len()));
                out.insert("updated".into(), Value::Array(updated));
                executed(out)
            },
        ),
        Clip::GrooveGet { track, clip } => {
            run_track_clip(runtime, "clip groove get", "clip_groove_get", *track, *clip)
        }
        Clip::GrooveSet {
            track,
            clip,
            target,
        } => execute_command(
            runtime,
            "clip groove set",
            json!({ "track": track, "clip": clip, "target": target }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_target = require_groove_target(target)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_groove_set",
                    json!({ "track": valid_track, "clip": valid_clip, "target": valid_target }),
                )?)
            },
        ),
        Clip::GrooveAmountSet { track, clip, value } => execute_command(
            runtime,
            "clip groove amount set",
            json!({ "track": track, "clip": clip, "value": value }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let valid_value = crate::remote::require_float_in_range(
                    "value",
                    *value,
                    0.0,
                    1.0,
                    "Use a groove amount in the 0.0-1.0 range.",
                )?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_groove_amount_set",
                    json!({ "track": valid_track, "clip": valid_clip, "value": valid_value }),
                )?)
            },
        ),
        Clip::GrooveClear { track, clip } => execute_command(
            runtime,
            "clip groove clear",
            json!({ "track": track, "clip": clip }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                let args = json!({ "track": valid_track, "clip": valid_clip });
                match call(&mut client, "clip_groove_clear", args) {
                    // Live 12.4's API rejects clip.groove = None: pick None in Live's clip view.
                    Err(Stop::Error(error))
                        if crate::gui::live_ax::gui_fallback_allowed(&error, runtime.headless) =>
                    {
                        executed(crate::gui::live_ax::clear_groove(
                            &mut client,
                            valid_track,
                            valid_clip,
                        )?)
                    }
                    result => executed(result?),
                }
            },
        ),
        Clip::Props(cmd) => props::execute(cmd, runtime),
        Clip::Notes(cmd) => notes::execute(cmd, runtime),
        Clip::Envelope(cmd) => envelope::execute(cmd, runtime),
        Clip::Theory(cmd) => crate::clip_theory::cmds::execute_clip_theory(cmd, runtime),
    }
}

pub(crate) fn run_track_clip(
    runtime: &Runtime,
    command_name: &str,
    remote_command: &str,
    track: i64,
    clip: i64,
) -> Option<ExitCode> {
    execute_command(
        runtime,
        command_name,
        json!({ "track": track, "clip": clip }),
        || {
            let (valid_track, valid_clip) = validate_track_and_clip(track, clip)?;
            let mut client = runtime.client()?;
            executed(call(
                &mut client,
                remote_command,
                json!({ "track": valid_track, "clip": valid_clip }),
            )?)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_accepts_clip_root_active_color_name_and_groove() {
        assert!(matches!(
            parse(&words("create 0 0 --length 4")),
            Some(Clip::Create {
                track: 0,
                clip: 0,
                length
            }) if length == 4.0
        ));
        assert!(matches!(
            parse(&words("duplicate 0 0 1")),
            Some(Clip::Duplicate {
                track: 0,
                src_clip: 0,
                dst_clip: Some(1),
                to: None
            })
        ));
        assert!(matches!(
            parse(&words("duplicate-many 0 0 --to 2,4,5")),
            Some(Clip::DuplicateMany {
                track: 0,
                src_clip: 0,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("place-pattern 0 --clip 0 --scenes Intro,Drop")),
            Some(Clip::PlacePattern {
                track: 0,
                clip: 0,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("active set 0 0 false")),
            Some(Clip::ActiveSet {
                track: 0,
                clip: 0,
                value: false
            })
        ));
        assert!(matches!(
            parse(&words("color set 0 0 16711680")),
            Some(Clip::ColorSet {
                track: 0,
                clip: 0,
                color: 16_711_680
            })
        ));
        assert!(matches!(
            parse(&words("name set-many 0 --map 1:Main,2:Var")),
            Some(Clip::NameSetMany { track: 0, .. })
        ));
        assert!(matches!(
            parse(&words("groove amount set 0 0 0.6")),
            Some(Clip::GrooveAmountSet {
                track: 0,
                clip: 0,
                value
            }) if value == 0.6
        ));
        assert!(matches!(
            parse(&words(
                "cut-to-drum-rack --source-track 1 --source-clip 0 --slice-count 8"
            )),
            Some(Clip::CutToDrumRack(_))
        ));
    }

    #[test]
    fn parse_covers_chords_melody_and_defers_usage_errors() {
        assert!(matches!(
            parse(&words("chords set 0 0 --progression I|V")),
            Some(Clip::Theory(_))
        ));
        assert!(matches!(
            parse(&words("melody set 0 0 --text c3:4")),
            Some(Clip::Theory(_))
        ));
        assert!(matches!(
            parse(&words("notes add 0 0 --pattern c3")),
            Some(Clip::Notes(_))
        ));
        assert!(matches!(
            parse(&words("notes import-midi 0 0 --file a.mid")),
            Some(Clip::Notes(_))
        ));
        assert!(matches!(
            parse(&words("notes export-midi 0 0 --out a.mid")),
            Some(Clip::Notes(_))
        ));
        assert!(matches!(
            parse(&words("notes groove extract 0 0")),
            Some(Clip::Notes(_))
        ));
        assert!(matches!(
            parse(&words("notes analyze 0 0")),
            Some(Clip::Notes(_))
        ));
        assert!(matches!(
            parse(&words(
                "notes transpose-in-scale 0 0 --root C --scale major --degrees 1"
            )),
            Some(Clip::Notes(_))
        ));
        for line in [
            "",
            "create --help",
            "create -1 0",
            "duplicate-many 0 0",
            "place-pattern 0 --clip 0",
            "cut-to-drum-rack --help",
            "chords set --help",
            "melody set 0 0 --unknown x",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
