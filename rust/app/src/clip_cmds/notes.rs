//! Clip MIDI note commands, as in `commands/clip/_notes_commands.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::notes::{
    parse_notes_input, require_mutually_exclusive_note_sources, require_non_negative_float,
    validate_clip_note_filters,
};
use crate::remote::{
    call, executed, parse_int_arg, parse_signed_float_arg, require_float_in_range,
    require_non_empty_string, resolve_uri_or_path_target,
};
use crate::runtime::{Runtime, execute_command};

use super::{
    parse_mixed_args, parse_track_clip_from_pos, require_int_in_range, take_val, validate_clip,
    validate_track, validate_track_and_clip,
};

const IMPORT_BROWSER_TARGET_HINT: &str = "Use a browser path or URI for a .alc MIDI clip item.";

#[derive(Clone, Copy)]
pub struct NoteFilterOpts {
    pub start_time: Option<f64>,
    pub end_time: Option<f64>,
    pub pitch: Option<i64>,
}

pub enum NotesCmd {
    Add {
        track: i64,
        clip: i64,
        notes_json: Option<String>,
        notes_file: Option<String>,
        pattern: Option<String>,
        pattern_length: f64,
        velocity: i64,
        gate: f64,
        cycles: i64,
        seed: Option<i64>,
    },
    Get {
        track: i64,
        clip: i64,
        filters: NoteFilterOpts,
    },
    Clear {
        track: i64,
        clip: i64,
        filters: NoteFilterOpts,
    },
    Replace {
        track: i64,
        clip: i64,
        notes_json: Option<String>,
        notes_file: Option<String>,
        filters: NoteFilterOpts,
    },
    Update {
        track: i64,
        clip: i64,
        notes_json: Option<String>,
        notes_file: Option<String>,
    },
    ImportBrowser {
        track: i64,
        clip: i64,
        target: String,
        mode: String,
        import_length: bool,
        import_groove: bool,
    },
    Quantize {
        track: i64,
        clip: i64,
        grid: String,
        strength: f64,
        filters: NoteFilterOpts,
    },
    Humanize {
        track: i64,
        clip: i64,
        timing: f64,
        velocity: i64,
        filters: NoteFilterOpts,
    },
    VelocityScale {
        track: i64,
        clip: i64,
        scale: f64,
        offset: i64,
        filters: NoteFilterOpts,
    },
    Transpose {
        track: i64,
        clip: i64,
        semitones: i64,
        filters: NoteFilterOpts,
    },
    Theory(crate::clip_theory::cmds::NotesTheoryCmd),
}

pub(crate) fn apply_filter_opt<'a>(
    filters: &mut NoteFilterOpts,
    name: &str,
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<bool> {
    match name {
        "--start-time" => {
            if filters.start_time.is_some() {
                return None;
            }
            filters.start_time = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(true)
        }
        "--end-time" => {
            if filters.end_time.is_some() {
                return None;
            }
            filters.end_time = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(true)
        }
        "--pitch" => {
            if filters.pitch.is_some() {
                return None;
            }
            filters.pitch = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(true)
        }
        _ => Some(false),
    }
}

fn parse_add(rest: &[String]) -> Option<NotesCmd> {
    let mut notes_json: Option<String> = None;
    let mut notes_file: Option<String> = None;
    let mut pattern: Option<String> = None;
    let mut pattern_length: Option<f64> = None;
    let mut velocity: Option<i64> = None;
    let mut gate: Option<f64> = None;
    let mut cycles: Option<i64> = None;
    let mut seed: Option<i64> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--notes-json" if notes_json.is_none() => {
            notes_json = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--notes-file" if notes_file.is_none() => {
            notes_file = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--pattern" if pattern.is_none() => {
            pattern = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--pattern-length" if pattern_length.is_none() => {
            pattern_length = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--velocity" if velocity.is_none() => {
            velocity = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--gate" if gate.is_none() => {
            gate = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
            Some(())
        }
        "--cycles" if cycles.is_none() => {
            cycles = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        "--seed" if seed.is_none() => {
            seed = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::Add {
        track,
        clip,
        notes_json,
        notes_file,
        pattern,
        pattern_length: pattern_length.unwrap_or(4.0),
        velocity: velocity.unwrap_or(100),
        gate: gate.unwrap_or(1.0),
        cycles: cycles.unwrap_or(1),
        seed,
    })
}

fn parse_filter_only(rest: &[String]) -> Option<(i64, i64, NoteFilterOpts)> {
    let mut filters = NoteFilterOpts {
        start_time: None,
        end_time: None,
        pitch: None,
    };
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            Some(())
        } else {
            None
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some((track, clip, filters))
}

fn parse_replace(rest: &[String]) -> Option<NotesCmd> {
    let mut notes_json: Option<String> = None;
    let mut notes_file: Option<String> = None;
    let mut filters = NoteFilterOpts {
        start_time: None,
        end_time: None,
        pitch: None,
    };
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--notes-json" if notes_json.is_none() => {
                notes_json = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--notes-file" if notes_file.is_none() => {
                notes_file = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::Replace {
        track,
        clip,
        notes_json,
        notes_file,
        filters,
    })
}

fn parse_update(rest: &[String]) -> Option<NotesCmd> {
    let mut notes_json: Option<String> = None;
    let mut notes_file: Option<String> = None;
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| match name {
        "--notes-json" if notes_json.is_none() => {
            notes_json = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--notes-file" if notes_file.is_none() => {
            notes_file = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::Update {
        track,
        clip,
        notes_json,
        notes_file,
    })
}

fn parse_import_browser(rest: &[String]) -> Option<NotesCmd> {
    let mut mode: Option<String> = None;
    let mut import_length: Option<bool> = None;
    let mut import_groove: Option<bool> = None;
    let pos = parse_mixed_args(rest, 3, |name, inline, iter| match name {
        "--mode" if mode.is_none() => {
            mode = Some(take_val(inline, iter)?.to_string());
            Some(())
        }
        "--import-length" if inline.is_none() && import_length.is_none() => {
            import_length = Some(true);
            Some(())
        }
        "--no-import-length" if inline.is_none() && import_length.is_none() => {
            import_length = Some(false);
            Some(())
        }
        "--import-groove" if inline.is_none() && import_groove.is_none() => {
            import_groove = Some(true);
            Some(())
        }
        "--no-import-groove" if inline.is_none() && import_groove.is_none() => {
            import_groove = Some(false);
            Some(())
        }
        _ => None,
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::ImportBrowser {
        track,
        clip,
        target: pos[2].0.clone(),
        mode: mode.unwrap_or_else(|| "replace".to_string()),
        import_length: import_length.unwrap_or(false),
        import_groove: import_groove.unwrap_or(false),
    })
}

fn parse_quantize(rest: &[String]) -> Option<NotesCmd> {
    let mut grid: Option<String> = None;
    let mut strength: Option<f64> = None;
    let mut filters = NoteFilterOpts {
        start_time: None,
        end_time: None,
        pitch: None,
    };
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--grid" if grid.is_none() => {
                grid = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--strength" if strength.is_none() => {
                strength = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::Quantize {
        track,
        clip,
        grid: grid.unwrap_or_else(|| "1/16".to_string()),
        strength: strength.unwrap_or(1.0),
        filters,
    })
}

fn parse_humanize(rest: &[String]) -> Option<NotesCmd> {
    let mut timing: Option<f64> = None;
    let mut velocity: Option<i64> = None;
    let mut filters = NoteFilterOpts {
        start_time: None,
        end_time: None,
        pitch: None,
    };
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--timing" if timing.is_none() => {
                timing = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--velocity" if velocity.is_none() => {
                velocity = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::Humanize {
        track,
        clip,
        timing: timing?,
        velocity: velocity?,
        filters,
    })
}

fn parse_velocity_scale(rest: &[String]) -> Option<NotesCmd> {
    let mut scale: Option<f64> = None;
    let mut offset: Option<i64> = None;
    let mut filters = NoteFilterOpts {
        start_time: None,
        end_time: None,
        pitch: None,
    };
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--scale" if scale.is_none() => {
                scale = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--offset" if offset.is_none() => {
                offset = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::VelocityScale {
        track,
        clip,
        scale: scale?,
        offset: offset?,
        filters,
    })
}

fn parse_transpose(rest: &[String]) -> Option<NotesCmd> {
    let mut semitones: Option<i64> = None;
    let mut filters = NoteFilterOpts {
        start_time: None,
        end_time: None,
        pitch: None,
    };
    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_filter_opt(&mut filters, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--semitones" if semitones.is_none() => {
                semitones = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(NotesCmd::Transpose {
        track,
        clip,
        semitones: semitones?,
        filters,
    })
}

pub fn parse(tail: &[String]) -> Option<NotesCmd> {
    let (sub, rest) = tail.split_first()?;
    match sub.as_str() {
        "add" => parse_add(rest),
        "get" => {
            let (track, clip, filters) = parse_filter_only(rest)?;
            Some(NotesCmd::Get {
                track,
                clip,
                filters,
            })
        }
        "clear" => {
            let (track, clip, filters) = parse_filter_only(rest)?;
            Some(NotesCmd::Clear {
                track,
                clip,
                filters,
            })
        }
        "replace" => parse_replace(rest),
        "update" => parse_update(rest),
        "import-browser" => parse_import_browser(rest),
        "quantize" => parse_quantize(rest),
        "humanize" => parse_humanize(rest),
        "velocity-scale" => parse_velocity_scale(rest),
        "transpose" => parse_transpose(rest),
        other => crate::clip_theory::cmds::parse_notes_theory(other, rest).map(NotesCmd::Theory),
    }
}

pub(crate) fn validate_transform_filters(
    track: i64,
    clip: i64,
    filters: NoteFilterOpts,
) -> Result<Value, Stop> {
    validate_track_and_clip(track, clip)?;
    validate_clip_note_filters(filters.start_time, filters.end_time, filters.pitch)
}

pub(crate) fn build_note_wire(
    track: i64,
    clip: i64,
    filters: Option<&Value>,
    notes: Option<Vec<Value>>,
) -> Value {
    let mut map = Map::new();
    map.insert("track".into(), json!(track));
    map.insert("clip".into(), json!(clip));
    if let Some(n) = notes {
        map.insert("notes".into(), Value::Array(n));
    }
    if let Some(f) = filters {
        for key in ["start_time", "end_time", "pitch"] {
            if let Some(v) = f.get(key)
                && !v.is_null()
            {
                map.insert(key.into(), v.clone());
            }
        }
    }
    Value::Object(map)
}

pub fn execute(cmd: &NotesCmd, runtime: &Runtime) -> Option<ExitCode> {
    match cmd {
        NotesCmd::Add {
            track,
            clip,
            notes_json,
            notes_file,
            pattern,
            pattern_length,
            velocity,
            gate,
            cycles,
            seed,
        } => execute_command(
            runtime,
            "clip notes add",
            json!({ "track": track, "clip": clip }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                require_mutually_exclusive_note_sources(
                    notes_json.as_deref(),
                    notes_file.as_deref(),
                    pattern.as_deref(),
                )?;
                let notes = match pattern.as_deref() {
                    Some(pat) => crate::clip_theory::pattern::parse_pattern_notes(
                        pat,
                        *pattern_length,
                        *velocity,
                        *gate,
                        *cycles,
                        *seed,
                    )?,
                    None => parse_notes_input(notes_json.as_deref(), notes_file.as_deref(), false)?,
                };
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "add_notes_to_clip",
                    build_note_wire(valid_track, valid_clip, None, Some(notes)),
                )?)
            },
        ),
        NotesCmd::Get {
            track,
            clip,
            filters,
        } => execute_command(
            runtime,
            "clip notes get",
            json!({
                "track": track,
                "clip": clip,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "get_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?)
            },
        ),
        NotesCmd::Clear {
            track,
            clip,
            filters,
        } => execute_command(
            runtime,
            "clip notes clear",
            json!({
                "track": track,
                "clip": clip,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clear_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), None),
                )?)
            },
        ),
        NotesCmd::Replace {
            track,
            clip,
            notes_json,
            notes_file,
            filters,
        } => execute_command(
            runtime,
            "clip notes replace",
            json!({
                "track": track,
                "clip": clip,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let notes = parse_notes_input(notes_json.as_deref(), notes_file.as_deref(), false)?;
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "replace_clip_notes",
                    build_note_wire(*track, *clip, Some(&valid_filters), Some(notes)),
                )?)
            },
        ),
        NotesCmd::Update {
            track,
            clip,
            notes_json,
            notes_file,
        } => execute_command(
            runtime,
            "clip notes update",
            json!({ "track": track, "clip": clip }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let notes = parse_notes_input(notes_json.as_deref(), notes_file.as_deref(), true)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "update_clip_notes",
                    build_note_wire(valid_track, valid_clip, None, Some(notes)),
                )?)
            },
        ),
        NotesCmd::ImportBrowser {
            track,
            clip,
            target,
            mode,
            import_length,
            import_groove,
        } => execute_command(
            runtime,
            "clip notes import-browser",
            json!({
                "track": track,
                "clip": clip,
                "target": target,
                "mode": mode,
                "import_length": import_length,
                "import_groove": import_groove,
            }),
            || {
                let valid_track = validate_track(*track)?;
                let valid_clip =
                    validate_clip(*clip, "clip", "Use a valid destination clip slot index.")?;
                if !mode.is_ascii() {
                    return Err(Stop::Fallback);
                }
                let valid_mode =
                    require_non_empty_string("mode", mode, "Use --mode replace or append.")?
                        .to_ascii_lowercase();
                if !matches!(valid_mode.as_str(), "replace" | "append") {
                    return Err(AppError::invalid_argument(
                        format!("mode must be one of replace/append, got {mode}"),
                        "Use --mode replace or append.",
                    )
                    .into());
                }
                let (valid_uri, valid_path) = match resolve_uri_or_path_target(target) {
                    Ok(pair) => pair,
                    Err(Stop::Error(mut err)) => {
                        if err.message.starts_with("target must include '/'") {
                            err.hint = Some(IMPORT_BROWSER_TARGET_HINT.to_string());
                        }
                        return Err(Stop::Error(err));
                    }
                    Err(Stop::Fallback) => return Err(Stop::Fallback),
                };
                let mut wire = Map::new();
                wire.insert("target_track_mode".into(), json!("existing"));
                wire.insert("preserve_track_name".into(), json!(false));
                wire.insert("track".into(), json!(valid_track));
                if let Some(u) = valid_uri {
                    wire.insert("uri".into(), json!(u));
                }
                if let Some(p) = valid_path {
                    wire.insert("path".into(), json!(p));
                }
                wire.insert("clip_slot".into(), json!(valid_clip));
                wire.insert("notes_mode".into(), json!(valid_mode));
                wire.insert("import_length".into(), json!(import_length));
                wire.insert("import_groove".into(), json!(import_groove));
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "load_instrument_or_effect",
                    Value::Object(wire),
                )?)
            },
        ),
        NotesCmd::Quantize {
            track,
            clip,
            grid,
            strength,
            filters,
        } => execute_command(
            runtime,
            "clip notes quantize",
            json!({
                "track": track,
                "clip": clip,
                "grid": grid,
                "strength": strength,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let valid_grid = require_non_empty_string(
                    "grid",
                    grid,
                    "Pass a value like '1/16' or a positive beat value.",
                )?;
                let valid_strength = require_float_in_range(
                    "strength",
                    *strength,
                    0.0,
                    1.0,
                    "Use --strength in [0.0, 1.0].",
                )?;
                let Value::Object(mut wire) =
                    build_note_wire(*track, *clip, Some(&valid_filters), None)
                else {
                    unreachable!();
                };
                wire.insert("grid".into(), json!(valid_grid));
                wire.insert("strength".into(), json!(valid_strength));
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_notes_quantize",
                    Value::Object(wire),
                )?)
            },
        ),
        NotesCmd::Humanize {
            track,
            clip,
            timing,
            velocity,
            filters,
        } => execute_command(
            runtime,
            "clip notes humanize",
            json!({
                "track": track,
                "clip": clip,
                "timing": timing,
                "velocity": velocity,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let valid_timing = require_non_negative_float(
                    "timing",
                    *timing,
                    "Use a non-negative --timing value.",
                )?;
                let valid_velocity = require_int_in_range(
                    "velocity",
                    *velocity,
                    0,
                    127,
                    "Use --velocity in the 0-127 range.",
                )?;
                let Value::Object(mut wire) =
                    build_note_wire(*track, *clip, Some(&valid_filters), None)
                else {
                    unreachable!();
                };
                wire.insert("timing".into(), json!(valid_timing));
                wire.insert("velocity".into(), json!(valid_velocity));
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_notes_humanize",
                    Value::Object(wire),
                )?)
            },
        ),
        NotesCmd::VelocityScale {
            track,
            clip,
            scale,
            offset,
            filters,
        } => execute_command(
            runtime,
            "clip notes velocity-scale",
            json!({
                "track": track,
                "clip": clip,
                "scale": scale,
                "offset": offset,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let valid_scale = require_non_negative_float(
                    "scale",
                    *scale,
                    "Use a non-negative --scale value.",
                )?;
                let Value::Object(mut wire) =
                    build_note_wire(*track, *clip, Some(&valid_filters), None)
                else {
                    unreachable!();
                };
                wire.insert("scale".into(), json!(valid_scale));
                wire.insert("offset".into(), json!(offset));
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_notes_velocity_scale",
                    Value::Object(wire),
                )?)
            },
        ),
        NotesCmd::Transpose {
            track,
            clip,
            semitones,
            filters,
        } => execute_command(
            runtime,
            "clip notes transpose",
            json!({
                "track": track,
                "clip": clip,
                "semitones": semitones,
                "start_time": filters.start_time,
                "end_time": filters.end_time,
                "pitch": filters.pitch,
            }),
            || {
                let valid_filters = validate_transform_filters(*track, *clip, *filters)?;
                let Value::Object(mut wire) =
                    build_note_wire(*track, *clip, Some(&valid_filters), None)
                else {
                    unreachable!();
                };
                wire.insert("semitones".into(), json!(semitones));
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_notes_transpose",
                    Value::Object(wire),
                )?)
            },
        ),
        NotesCmd::Theory(cmd) => crate::clip_theory::cmds::execute_notes_theory(cmd, runtime),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_notes_and_theory_commands_and_defers_usage_errors() {
        assert!(matches!(
            parse(&words("add 0 0 --notes-json []")),
            Some(NotesCmd::Add {
                track: 0,
                clip: 0,
                notes_json: Some(_),
                notes_file: None,
                pattern: None,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("add 0 0 --pattern c3 --seed 1")),
            Some(NotesCmd::Add {
                track: 0,
                clip: 0,
                pattern: Some(_),
                seed: Some(1),
                ..
            })
        ));
        assert!(matches!(
            parse(&words("get 0 0 --start-time 0.0 --end-time 4.0 --pitch 60")),
            Some(NotesCmd::Get {
                track: 0,
                clip: 0,
                filters: NoteFilterOpts {
                    start_time: Some(0.0),
                    end_time: Some(4.0),
                    pitch: Some(60),
                },
            })
        ));
        assert!(matches!(
            parse(&words(
                "import-browser 0 1 sounds/Bass.alc --mode replace --import-length --no-import-groove"
            )),
            Some(NotesCmd::ImportBrowser {
                track: 0,
                clip: 1,
                import_length: true,
                import_groove: false,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("humanize 0 0 --timing 0.05 --velocity 5")),
            Some(NotesCmd::Humanize { velocity: 5, .. })
        ));
        assert!(matches!(
            parse(&words("velocity-scale 0 0 --scale 1.1 --offset -3")),
            Some(NotesCmd::VelocityScale { offset: -3, .. })
        ));
        for line in [
            "import-midi 0 0 --file a.mid",
            "export-midi 0 0 --out a.mid",
            "groove extract 0 0",
            "transpose-in-scale 0 0 --root C --scale major --degrees 1",
            "arpeggiate 0 0",
            "euclidean 0 0 --pitch 36 --steps 16 --pulses 4 --length 4",
            "ratchet 0 0 --division 2",
            "retrograde 0 0 --loop-length 4",
            "apply-groove 0 0 --groove-file g.json",
            "analyze 0 0",
        ] {
            assert!(
                matches!(parse(&words(line)), Some(NotesCmd::Theory(_))),
                "{line}"
            );
        }
        for line in [
            "",
            "add 0 0 --help",
            "import-midi 0 0",
            "groove other 0 0",
            "analyze 0 0 --unknown 1",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
