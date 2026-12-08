//! The `arrangement` command group, as in `commands/arrangement.py`, `_arrangement_*.py`,
//! `commands/clip/_parsers.py`, and `client/_client_browser_scenes.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::notes::{
    parse_notes_input, require_absolute_path, require_mutually_exclusive_note_sources,
    require_non_negative_float, require_positive_float, validate_clip_note_filters,
};
use crate::pystr::{self, IntParse};
use crate::remote::{
    call, executed, parse_float_arg, parse_int_arg, parse_signed_float_arg, py_strip,
    require_non_empty_string, require_non_negative, resolve_uri_or_path_target,
};
use crate::runtime::{Runtime, execute_command};

const TRACK_HINT: &str = "Use a valid track index from 'ableton-cli tracks list'.";
const ARRANGEMENT_CLIP_INDEX_HINT: &str =
    "Use a valid arrangement clip index from 'ableton-cli arrangement clip list'.";

pub enum Arrangement {
    LocatorList,
    LocatorAdd {
        time: f64,
        name: String,
    },
    LocatorDelete {
        index: i64,
    },
    RecordStart,
    RecordStop,
    FromSession {
        scenes: String,
    },
    ClipList {
        track: Option<i64>,
    },
    ClipCreate {
        track: i64,
        start: f64,
        length: f64,
        audio_path: Option<String>,
        notes_json: Option<String>,
        notes_file: Option<String>,
        pattern: Option<String>,
        pattern_length: f64,
        velocity: i64,
        gate: f64,
    },
    ClipDelete {
        track: i64,
        index: Option<i64>,
        start: Option<f64>,
        end: Option<f64>,
        all: bool,
    },
    ClipPropsGet {
        track: i64,
        index: i64,
    },
    ClipLoopSet {
        track: i64,
        index: i64,
        start: f64,
        end: f64,
        enabled: String,
    },
    ClipMarkerSet {
        track: i64,
        index: i64,
        start_marker: f64,
        end_marker: f64,
    },
    ClipWarpGet {
        track: i64,
        index: i64,
    },
    ClipWarpSet {
        track: i64,
        index: i64,
        enabled: String,
        mode: Option<String>,
    },
    ClipGainSet {
        track: i64,
        index: i64,
        db: f64,
    },
    ClipTransposeSet {
        track: i64,
        index: i64,
        semitones: i64,
    },
    ClipFileReplace {
        track: i64,
        index: i64,
        audio_path: String,
    },
    ClipNotesAdd {
        track: i64,
        index: i64,
        notes_json: Option<String>,
        notes_file: Option<String>,
    },
    ClipNotesGet {
        track: i64,
        index: i64,
        start_time: Option<f64>,
        end_time: Option<f64>,
        pitch: Option<i64>,
    },
    ClipNotesClear {
        track: i64,
        index: i64,
        start_time: Option<f64>,
        end_time: Option<f64>,
        pitch: Option<i64>,
    },
    ClipNotesReplace {
        track: i64,
        index: i64,
        notes_json: Option<String>,
        notes_file: Option<String>,
        start_time: Option<f64>,
        end_time: Option<f64>,
        pitch: Option<i64>,
    },
    ClipNotesImportBrowser {
        track: i64,
        index: i64,
        target: String,
        mode: String,
        import_length: bool,
        import_groove: bool,
    },
}

struct PosArg<'a> {
    raw: &'a str,
    after_dd: bool,
}

impl PosArg<'_> {
    fn as_int(&self) -> Option<i64> {
        parse_int_arg(self.raw, self.after_dd)
    }

    fn as_float(&self) -> Option<f64> {
        if self.after_dd {
            parse_signed_float_arg(self.raw)
        } else {
            parse_float_arg(self.raw)
        }
    }

    fn as_text(&self) -> String {
        self.raw.to_string()
    }
}

struct ScannedArgs<'a> {
    positionals: Vec<PosArg<'a>>,
    values: Vec<(&'static str, &'a str)>,
    flags: Vec<&'static str>,
    paired: Vec<(&'static str, bool)>,
}

impl<'a> ScannedArgs<'a> {
    fn value(&self, key: &str) -> Option<&'a str> {
        self.values.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    fn opt_float(&self, key: &str) -> Option<Option<f64>> {
        self.value(key)
            .map(|v| parse_signed_float_arg(v).ok_or(()))
            .transpose()
            .ok()
    }

    fn opt_int(&self, key: &str) -> Option<Option<i64>> {
        self.value(key)
            .map(|v| parse_int_arg(v, true).ok_or(()))
            .transpose()
            .ok()
    }

    fn has_flag(&self, key: &str) -> bool {
        self.flags.contains(&key)
    }

    fn paired(&self, key: &str) -> Option<bool> {
        self.paired.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }
}

fn split_flag(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((n, v)) if n.starts_with("--") => (n, Some(v)),
        _ => (token, None),
    }
}

fn scan_args<'a>(
    tokens: &'a [String],
    value_opts: &[&'static str],
    bool_flags: &[&'static str],
    paired_bools: &[(&'static str, &'static str, &'static str)],
) -> Option<ScannedArgs<'a>> {
    let mut out = ScannedArgs {
        positionals: Vec::new(),
        values: Vec::new(),
        flags: Vec::new(),
        paired: Vec::new(),
    };
    let mut after_dd = false;
    let mut iter = tokens.iter();

    while let Some(token) = iter.next() {
        if after_dd || !token.starts_with('-') || token == "-" {
            out.positionals.push(PosArg {
                raw: token,
                after_dd,
            });
            continue;
        }
        if token == "--" {
            after_dd = true;
            continue;
        }
        let (name, inline) = split_flag(token);
        if let Some(&key) = value_opts.iter().find(|&&opt| opt == name) {
            if out.value(key).is_some() {
                return None;
            }
            let val = match inline {
                Some(v) => v,
                None => iter.next()?.as_str(),
            };
            out.values.push((key, val));
        } else if let Some(&key) = bool_flags.iter().find(|&&flag| flag == name) {
            if inline.is_some() || out.has_flag(key) {
                return None;
            }
            out.flags.push(key);
        } else if let Some(&(key, pos_flag, _)) = paired_bools
            .iter()
            .find(|&&(_, pos, neg)| name == pos || name == neg)
        {
            if inline.is_some() || out.paired(key).is_some() {
                return None;
            }
            out.paired.push((key, name == pos_flag));
        } else {
            return None;
        }
    }

    Some(out)
}

fn parse_clip_create(rest: &[String]) -> Option<Arrangement> {
    let scanned = scan_args(
        rest,
        &[
            "--start",
            "--length",
            "--audio-path",
            "--notes-json",
            "--notes-file",
            "--pattern",
            "--pattern-length",
            "--velocity",
            "--gate",
        ],
        &[],
        &[],
    )?;
    let [track_arg] = scanned.positionals.as_slice() else {
        return None;
    };
    let track = track_arg.as_int()?;
    let start = parse_signed_float_arg(scanned.value("--start")?)?;
    let length = parse_signed_float_arg(scanned.value("--length")?)?;
    let pattern_length = match scanned.value("--pattern-length") {
        Some(pl) => parse_signed_float_arg(pl)?,
        None => 4.0,
    };
    let velocity = match scanned.value("--velocity") {
        Some(vel) => parse_int_arg(vel, true)?,
        None => 100,
    };
    let gate = match scanned.value("--gate") {
        Some(g) => parse_signed_float_arg(g)?,
        None => 1.0,
    };
    Some(Arrangement::ClipCreate {
        track,
        start,
        length,
        audio_path: scanned.value("--audio-path").map(str::to_string),
        notes_json: scanned.value("--notes-json").map(str::to_string),
        notes_file: scanned.value("--notes-file").map(str::to_string),
        pattern: scanned.value("--pattern").map(str::to_string),
        pattern_length,
        velocity,
        gate,
    })
}

fn parse_clip_delete(rest: &[String]) -> Option<Arrangement> {
    let scanned = scan_args(rest, &["--start", "--end"], &["--all"], &[])?;
    let (track, index) = match scanned.positionals.as_slice() {
        [track_arg] => (track_arg.as_int()?, None),
        [track_arg, index_arg] => (track_arg.as_int()?, Some(index_arg.as_int()?)),
        _ => return None,
    };
    let start = scanned.opt_float("--start")?;
    let end = scanned.opt_float("--end")?;
    Some(Arrangement::ClipDelete {
        track,
        index,
        start,
        end,
        all: scanned.has_flag("--all"),
    })
}

fn parse_track_and_index(rest: &[String]) -> Option<(i64, i64)> {
    let scanned = scan_args(rest, &[], &[], &[])?;
    let [track_arg, index_arg] = scanned.positionals.as_slice() else {
        return None;
    };
    Some((track_arg.as_int()?, index_arg.as_int()?))
}

struct NoteFilterArgs {
    track: i64,
    index: i64,
    start_time: Option<f64>,
    end_time: Option<f64>,
    pitch: Option<i64>,
}

fn parse_clip_notes_filter(rest: &[String]) -> Option<NoteFilterArgs> {
    let scanned = scan_args(rest, &["--start-time", "--end-time", "--pitch"], &[], &[])?;
    let [track_arg, index_arg] = scanned.positionals.as_slice() else {
        return None;
    };
    let start_time = scanned.opt_float("--start-time")?;
    let end_time = scanned.opt_float("--end-time")?;
    let pitch = scanned.opt_int("--pitch")?;
    Some(NoteFilterArgs {
        track: track_arg.as_int()?,
        index: index_arg.as_int()?,
        start_time,
        end_time,
        pitch,
    })
}

fn parse_clip_notes(rest: &[String]) -> Option<Arrangement> {
    let (sub, tail) = rest.split_first()?;
    match sub.as_str() {
        "add" => {
            let scanned = scan_args(tail, &["--notes-json", "--notes-file"], &[], &[])?;
            let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            Some(Arrangement::ClipNotesAdd {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                notes_json: scanned.value("--notes-json").map(str::to_string),
                notes_file: scanned.value("--notes-file").map(str::to_string),
            })
        }
        "get" => {
            let f = parse_clip_notes_filter(tail)?;
            Some(Arrangement::ClipNotesGet {
                track: f.track,
                index: f.index,
                start_time: f.start_time,
                end_time: f.end_time,
                pitch: f.pitch,
            })
        }
        "clear" => {
            let f = parse_clip_notes_filter(tail)?;
            Some(Arrangement::ClipNotesClear {
                track: f.track,
                index: f.index,
                start_time: f.start_time,
                end_time: f.end_time,
                pitch: f.pitch,
            })
        }
        "replace" => {
            let scanned = scan_args(
                tail,
                &[
                    "--notes-json",
                    "--notes-file",
                    "--start-time",
                    "--end-time",
                    "--pitch",
                ],
                &[],
                &[],
            )?;
            let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            let start_time = scanned.opt_float("--start-time")?;
            let end_time = scanned.opt_float("--end-time")?;
            let pitch = scanned.opt_int("--pitch")?;
            Some(Arrangement::ClipNotesReplace {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                notes_json: scanned.value("--notes-json").map(str::to_string),
                notes_file: scanned.value("--notes-file").map(str::to_string),
                start_time,
                end_time,
                pitch,
            })
        }
        "import-browser" => {
            let scanned = scan_args(
                tail,
                &["--mode"],
                &[],
                &[
                    ("import_length", "--import-length", "--no-import-length"),
                    ("import_groove", "--import-groove", "--no-import-groove"),
                ],
            )?;
            let [track_arg, index_arg, target_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            Some(Arrangement::ClipNotesImportBrowser {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                target: target_arg.as_text(),
                mode: scanned.value("--mode").unwrap_or("replace").to_string(),
                import_length: scanned.paired("import_length").unwrap_or(false),
                import_groove: scanned.paired("import_groove").unwrap_or(false),
            })
        }
        _ => None,
    }
}

fn parse_clip(rest: &[String]) -> Option<Arrangement> {
    let (sub, tail) = rest.split_first()?;
    match sub.as_str() {
        "create" => parse_clip_create(tail),
        "list" => {
            let scanned = scan_args(tail, &["--track"], &[], &[])?;
            if !scanned.positionals.is_empty() {
                return None;
            }
            let track = scanned.opt_int("--track")?;
            Some(Arrangement::ClipList { track })
        }
        "delete" => parse_clip_delete(tail),
        "notes" => parse_clip_notes(tail),
        "props" if tail.first().map(String::as_str) == Some("get") => {
            let (track, index) = parse_track_and_index(&tail[1..])?;
            Some(Arrangement::ClipPropsGet { track, index })
        }
        "loop" if tail.first().map(String::as_str) == Some("set") => {
            let scanned = scan_args(&tail[1..], &["--start", "--end", "--enabled"], &[], &[])?;
            let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            Some(Arrangement::ClipLoopSet {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                start: parse_signed_float_arg(scanned.value("--start")?)?,
                end: parse_signed_float_arg(scanned.value("--end")?)?,
                enabled: scanned.value("--enabled")?.to_string(),
            })
        }
        "marker" if tail.first().map(String::as_str) == Some("set") => {
            let scanned = scan_args(&tail[1..], &["--start-marker", "--end-marker"], &[], &[])?;
            let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            Some(Arrangement::ClipMarkerSet {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                start_marker: parse_signed_float_arg(scanned.value("--start-marker")?)?,
                end_marker: parse_signed_float_arg(scanned.value("--end-marker")?)?,
            })
        }
        "warp" => match tail.first().map(String::as_str)? {
            "get" => {
                let (track, index) = parse_track_and_index(&tail[1..])?;
                Some(Arrangement::ClipWarpGet { track, index })
            }
            "set" => {
                let scanned = scan_args(&tail[1..], &["--enabled", "--mode"], &[], &[])?;
                let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                    return None;
                };
                Some(Arrangement::ClipWarpSet {
                    track: track_arg.as_int()?,
                    index: index_arg.as_int()?,
                    enabled: scanned.value("--enabled")?.to_string(),
                    mode: scanned.value("--mode").map(str::to_string),
                })
            }
            _ => None,
        },
        "gain" if tail.first().map(String::as_str) == Some("set") => {
            let scanned = scan_args(&tail[1..], &["--db"], &[], &[])?;
            let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            Some(Arrangement::ClipGainSet {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                db: parse_signed_float_arg(scanned.value("--db")?)?,
            })
        }
        "transpose" if tail.first().map(String::as_str) == Some("set") => {
            let scanned = scan_args(&tail[1..], &["--semitones"], &[], &[])?;
            let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            Some(Arrangement::ClipTransposeSet {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                semitones: parse_int_arg(scanned.value("--semitones")?, true)?,
            })
        }
        "file" if tail.first().map(String::as_str) == Some("replace") => {
            let scanned = scan_args(&tail[1..], &["--audio-path"], &[], &[])?;
            let [track_arg, index_arg] = scanned.positionals.as_slice() else {
                return None;
            };
            Some(Arrangement::ClipFileReplace {
                track: track_arg.as_int()?,
                index: index_arg.as_int()?,
                audio_path: scanned.value("--audio-path")?.to_string(),
            })
        }
        _ => None,
    }
}

pub fn parse(args: &[String]) -> Option<Arrangement> {
    let (head, rest) = args.split_first()?;
    match head.as_str() {
        "locator" => {
            let (sub, tail) = rest.split_first()?;
            match sub.as_str() {
                "list" if tail.is_empty() => Some(Arrangement::LocatorList),
                "add" => {
                    let scanned = scan_args(tail, &[], &[], &[])?;
                    let [time_arg, name_arg] = scanned.positionals.as_slice() else {
                        return None;
                    };
                    Some(Arrangement::LocatorAdd {
                        time: time_arg.as_float()?,
                        name: name_arg.as_text(),
                    })
                }
                "delete" => {
                    let scanned = scan_args(tail, &[], &[], &[])?;
                    let [index_arg] = scanned.positionals.as_slice() else {
                        return None;
                    };
                    Some(Arrangement::LocatorDelete {
                        index: index_arg.as_int()?,
                    })
                }
                _ => None,
            }
        }
        "record" => match rest {
            [sub] if sub == "start" => Some(Arrangement::RecordStart),
            [sub] if sub == "stop" => Some(Arrangement::RecordStop),
            _ => None,
        },
        "from-session" => {
            let scanned = scan_args(rest, &["--scenes"], &[], &[])?;
            if !scanned.positionals.is_empty() {
                return None;
            }
            let raw_scenes = scanned.value("--scenes")?;
            // `_arrangement_session_commands.py` calls `require_non_empty_string` outside
            // `execute_command`, so empty/whitespace scenes raise an uncaught AppError on the original.
            let stripped = py_strip(raw_scenes).filter(|s| !s.is_empty())?;
            Some(Arrangement::FromSession {
                scenes: stripped.to_string(),
            })
        }
        "clip" => parse_clip(rest),
        _ => None,
    }
}

impl Arrangement {
    fn command_name(&self) -> &'static str {
        match self {
            Self::LocatorList => "arrangement locator list",
            Self::LocatorAdd { .. } => "arrangement locator add",
            Self::LocatorDelete { .. } => "arrangement locator delete",
            Self::RecordStart => "arrangement record start",
            Self::RecordStop => "arrangement record stop",
            Self::FromSession { .. } => "arrangement from-session",
            Self::ClipList { .. } => "arrangement clip list",
            Self::ClipCreate { .. } => "arrangement clip create",
            Self::ClipDelete { .. } => "arrangement clip delete",
            Self::ClipPropsGet { .. } => "arrangement clip props get",
            Self::ClipLoopSet { .. } => "arrangement clip loop set",
            Self::ClipMarkerSet { .. } => "arrangement clip marker set",
            Self::ClipWarpGet { .. } => "arrangement clip warp get",
            Self::ClipWarpSet { .. } => "arrangement clip warp set",
            Self::ClipGainSet { .. } => "arrangement clip gain set",
            Self::ClipTransposeSet { .. } => "arrangement clip transpose set",
            Self::ClipFileReplace { .. } => "arrangement clip file replace",
            Self::ClipNotesAdd { .. } => "arrangement clip notes add",
            Self::ClipNotesGet { .. } => "arrangement clip notes get",
            Self::ClipNotesClear { .. } => "arrangement clip notes clear",
            Self::ClipNotesReplace { .. } => "arrangement clip notes replace",
            Self::ClipNotesImportBrowser { .. } => "arrangement clip notes import-browser",
        }
    }

    fn args_json(&self) -> Value {
        match self {
            Self::LocatorList | Self::RecordStart | Self::RecordStop => json!({}),
            Self::LocatorAdd { time, name } => json!({ "time": time, "name": name }),
            Self::LocatorDelete { index } => json!({ "index": index }),
            Self::FromSession { scenes } => json!({ "scenes": scenes }),
            Self::ClipList { track } => json!({ "track": track }),
            Self::ClipCreate {
                track,
                start,
                length,
                audio_path,
                notes_json,
                notes_file,
                pattern,
                ..
            } => json!({
                "track": track,
                "start_time": start,
                "length": length,
                "audio_path": audio_path,
                "notes": notes_json.is_some() || notes_file.is_some() || pattern.is_some(),
            }),
            Self::ClipDelete {
                track,
                index,
                start,
                end,
                all,
            } => json!({
                "track": track,
                "index": index,
                "start": start,
                "end": end,
                "all": all,
            }),
            Self::ClipPropsGet { track, index } | Self::ClipWarpGet { track, index } => {
                json!({ "track": track, "index": index })
            }
            Self::ClipLoopSet {
                track,
                index,
                start,
                end,
                enabled,
            } => json!({
                "track": track,
                "index": index,
                "start": start,
                "end": end,
                "enabled": enabled,
            }),
            Self::ClipMarkerSet {
                track,
                index,
                start_marker,
                end_marker,
            } => json!({
                "track": track,
                "index": index,
                "start_marker": start_marker,
                "end_marker": end_marker,
            }),
            Self::ClipWarpSet {
                track,
                index,
                enabled,
                mode,
            } => json!({
                "track": track,
                "index": index,
                "enabled": enabled,
                "mode": mode,
            }),
            Self::ClipGainSet { track, index, db } => {
                json!({ "track": track, "index": index, "db": db })
            }
            Self::ClipTransposeSet {
                track,
                index,
                semitones,
            } => json!({ "track": track, "index": index, "semitones": semitones }),
            Self::ClipFileReplace {
                track,
                index,
                audio_path,
            } => json!({ "track": track, "index": index, "audio_path": audio_path }),
            Self::ClipNotesAdd { track, index, .. } => {
                json!({ "track": track, "index": index })
            }
            Self::ClipNotesGet {
                track,
                index,
                start_time,
                end_time,
                pitch,
            }
            | Self::ClipNotesClear {
                track,
                index,
                start_time,
                end_time,
                pitch,
            }
            | Self::ClipNotesReplace {
                track,
                index,
                start_time,
                end_time,
                pitch,
                ..
            } => json!({
                "track": track,
                "index": index,
                "start_time": start_time,
                "end_time": end_time,
                "pitch": pitch,
            }),
            Self::ClipNotesImportBrowser {
                track,
                index,
                target,
                mode,
                import_length,
                import_groove,
            } => json!({
                "track": track,
                "index": index,
                "target": target,
                "mode": mode,
                "import_length": import_length,
                "import_groove": import_groove,
            }),
        }
    }
}

fn require_track_index(track: i64) -> Result<i64, Stop> {
    require_non_negative("track", track, TRACK_HINT)
}

fn require_clip_index(index: i64) -> Result<i64, Stop> {
    require_non_negative("index", index, ARRANGEMENT_CLIP_INDEX_HINT)
}

fn parse_bool_option(name: &str, value: &str) -> Result<bool, Stop> {
    if !value.is_ascii() {
        return Err(Stop::Fallback);
    }
    match pystr::strip(value).to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(AppError::invalid_argument(
            format!(
                "{name} must be true or false, got {}",
                pystr::repr_str(value)
            ),
            &format!("Pass --{name} true or --{name} false."),
        )
        .into()),
    }
}

fn parse_import_mode(mode: &str) -> Result<String, Stop> {
    if !mode.is_ascii() {
        return Err(Stop::Fallback);
    }
    let valid = require_non_empty_string("mode", mode, "Use --mode replace or append.")?
        .to_ascii_lowercase();
    if !matches!(valid.as_str(), "replace" | "append") {
        return Err(AppError::invalid_argument(
            format!("mode must be one of replace/append, got {mode}"),
            "Use --mode replace or append.",
        )
        .into());
    }
    Ok(valid)
}

fn parse_arrangement_scene_durations(scenes: &str) -> Result<Vec<Value>, Stop> {
    let parsed =
        require_non_empty_string("scenes", scenes, "Use scene:duration pairs like 0:24,1:48.")?;
    let mut tokens = Vec::new();
    for raw in parsed.split(',') {
        let stripped = py_strip(raw).ok_or(Stop::Fallback)?;
        if stripped.is_empty() {
            return Err(AppError::invalid_argument(
                "--scenes contains an empty entry",
                "Use scene:duration pairs like 0:24,1:48.",
            )
            .into());
        }
        tokens.push(stripped);
    }

    let mut entries = Vec::with_capacity(tokens.len());
    for token in tokens {
        let Some((scene_raw, duration_raw)) = token.split_once(':') else {
            let shown = pystr::repr_ascii(token).ok_or(Stop::Fallback)?;
            return Err(AppError::invalid_argument(
                format!("Invalid scene:duration pair in --scenes: {shown}"),
                "Use scene:duration pairs like 0:24,1:48.",
            )
            .into());
        };
        let scene_text = py_strip(scene_raw).ok_or(Stop::Fallback)?;
        let duration_text = py_strip(duration_raw).ok_or(Stop::Fallback)?;
        if scene_text.is_empty() || duration_text.is_empty() {
            let shown = pystr::repr_ascii(token).ok_or(Stop::Fallback)?;
            return Err(AppError::invalid_argument(
                format!("Invalid scene:duration pair in --scenes: {shown}"),
                "Use scene:duration pairs like 0:24,1:48.",
            )
            .into());
        }
        let scene_index = match pystr::parse_int(scene_text) {
            IntParse::Value(v) => v,
            IntParse::Invalid => {
                let shown = pystr::repr_ascii(scene_text).ok_or(Stop::Fallback)?;
                return Err(AppError::invalid_argument(
                    format!("scene index must be an integer, got {shown}"),
                    "Use scene indexes like 0:24,1:48.",
                )
                .into());
            }
            IntParse::Unsupported => return Err(Stop::Fallback),
        };
        if scene_index < 0 {
            return Err(AppError::invalid_argument(
                format!("scene index must be >= 0, got {scene_index}"),
                "Use non-negative scene indexes in --scenes.",
            )
            .into());
        }
        let duration_beats = match parse_signed_float_arg(duration_text) {
            Some(v) => v,
            None => {
                if duration_text.is_ascii()
                    && !duration_text.contains('_')
                    && duration_text.parse::<f64>().is_err()
                {
                    let shown = pystr::repr_ascii(duration_text).ok_or(Stop::Fallback)?;
                    return Err(AppError::invalid_argument(
                        format!("duration must be numeric, got {shown}"),
                        "Use beat durations like 0:24,1:48.",
                    )
                    .into());
                }
                return Err(Stop::Fallback);
            }
        };
        if duration_beats <= 0.0 {
            return Err(AppError::invalid_argument(
                format!(
                    "duration must be > 0, got {}",
                    pystr::format_py_float(duration_beats)
                ),
                "Use positive beat durations in --scenes.",
            )
            .into());
        }
        entries.push(json!({
            "scene": scene_index,
            "duration_beats": duration_beats,
        }));
    }
    Ok(entries)
}

fn note_filter_wire(
    valid_track: i64,
    valid_index: i64,
    notes: Option<Vec<Value>>,
    filters: &Value,
) -> Value {
    let mut wire = Map::new();
    wire.insert("track".into(), json!(valid_track));
    wire.insert("index".into(), json!(valid_index));
    if let Some(items) = notes {
        wire.insert("notes".into(), Value::Array(items));
    }
    for key in ["start_time", "end_time", "pitch"] {
        if let Some(val) = filters.get(key)
            && !val.is_null()
        {
            wire.insert(key.into(), val.clone());
        }
    }
    Value::Object(wire)
}

fn build_wire_call(command: &Arrangement) -> Result<(&'static str, Value), Stop> {
    match command {
        Arrangement::LocatorList => Ok(("locators_list", json!({}))),
        Arrangement::LocatorAdd { time, name } => {
            let valid_time =
                require_non_negative_float("time", *time, "Use a non-negative beat position.")?;
            let valid_name =
                require_non_empty_string("name", name, "Pass a non-empty locator name.")?;
            Ok((
                "locator_add",
                json!({ "time": valid_time, "name": valid_name }),
            ))
        }
        Arrangement::LocatorDelete { index } => {
            let valid_index = require_non_negative(
                "index",
                *index,
                "Use a valid index from 'arrangement locator list'.",
            )?;
            Ok(("locator_delete", json!({ "index": valid_index })))
        }
        Arrangement::RecordStart => Ok(("arrangement_record_start", json!({}))),
        Arrangement::RecordStop => Ok(("arrangement_record_stop", json!({}))),
        Arrangement::FromSession { scenes } => {
            let parsed = parse_arrangement_scene_durations(scenes)?;
            Ok(("arrangement_from_session", json!({ "scenes": parsed })))
        }
        Arrangement::ClipList { track } => {
            let mut wire = Map::new();
            if let Some(t) = track {
                wire.insert("track".into(), json!(require_track_index(*t)?));
            }
            Ok(("arrangement_clip_list", Value::Object(wire)))
        }
        Arrangement::ClipCreate {
            track,
            start,
            length,
            audio_path,
            notes_json,
            notes_file,
            pattern,
            pattern_length,
            velocity,
            gate,
        } => {
            let valid_track = require_track_index(*track)?;
            let valid_start = require_non_negative_float(
                "start",
                *start,
                "Use a non-negative --start value in beats.",
            )?;
            let valid_length = require_positive_float(
                "length",
                *length,
                "Use a positive --length value in beats.",
            )?;
            let normalized_audio_path = match audio_path {
                Some(p) => Some(require_absolute_path(
                    "audio_path",
                    p,
                    "Pass an absolute file path for --audio-path.",
                )?),
                None => None,
            };
            require_mutually_exclusive_note_sources(
                notes_json.as_deref(),
                notes_file.as_deref(),
                pattern.as_deref(),
            )?;
            let notes = if let Some(pat) = pattern.as_deref() {
                Some(crate::clip_theory::pattern::parse_pattern_notes(
                    pat,
                    *pattern_length,
                    *velocity,
                    *gate,
                    1,
                    None,
                )?)
            } else if notes_json.is_some() || notes_file.is_some() {
                Some(parse_notes_input(
                    notes_json.as_deref(),
                    notes_file.as_deref(),
                    false,
                )?)
            } else {
                None
            };
            if normalized_audio_path.is_some() && notes.is_some() {
                return Err(AppError::invalid_argument(
                    "--audio-path and --notes-json/--notes-file/--pattern are mutually exclusive",
                    "Use notes options for MIDI clips or --audio-path for audio clips.",
                )
                .into());
            }
            let mut wire = Map::new();
            wire.insert("track".into(), json!(valid_track));
            wire.insert("start_time".into(), json!(valid_start));
            wire.insert("length".into(), json!(valid_length));
            if let Some(path) = normalized_audio_path {
                wire.insert("audio_path".into(), json!(path));
            }
            if let Some(items) = notes {
                wire.insert("notes".into(), Value::Array(items));
            }
            Ok(("arrangement_clip_create", Value::Object(wire)))
        }
        Arrangement::ClipDelete {
            track,
            index,
            start,
            end,
            all,
        } => {
            let valid_track = require_track_index(*track)?;
            let valid_index = index.map(require_clip_index).transpose()?;
            let has_range = start.is_some() || end.is_some();
            if has_range && (start.is_none() || end.is_none()) {
                return Err(AppError::invalid_argument(
                    "--start and --end must be provided together for range delete mode",
                    "Use both --start and --end, or use index/--all mode.",
                )
                .into());
            }
            let mode_count =
                usize::from(valid_index.is_some()) + usize::from(has_range) + usize::from(*all);
            if mode_count != 1 {
                return Err(AppError::invalid_argument(
                    "Exactly one delete mode must be selected: index, range, or --all",
                    "Use one of: <index> | --start/--end | --all.",
                )
                .into());
            }
            let (valid_start, valid_end) = if has_range {
                let s = require_non_negative_float(
                    "start",
                    start.expect("checked"),
                    "Use a non-negative --start value in beats.",
                )?;
                let e = require_non_negative_float(
                    "end",
                    end.expect("checked"),
                    "Use a non-negative --end value in beats.",
                )?;
                if e <= s {
                    return Err(AppError::invalid_argument(
                        format!(
                            "end must be greater than start (start={}, end={})",
                            pystr::format_py_float(s),
                            pystr::format_py_float(e)
                        ),
                        "Use a valid [start, end) range with end > start.",
                    )
                    .into());
                }
                (Some(s), Some(e))
            } else {
                (None, None)
            };
            let mut wire = Map::new();
            wire.insert("track".into(), json!(valid_track));
            wire.insert("all".into(), json!(*all));
            if let Some(idx) = valid_index {
                wire.insert("index".into(), json!(idx));
            }
            if let Some(s) = valid_start {
                wire.insert("start".into(), json!(s));
            }
            if let Some(e) = valid_end {
                wire.insert("end".into(), json!(e));
            }
            Ok(("arrangement_clip_delete", Value::Object(wire)))
        }
        Arrangement::ClipPropsGet { track, index } => Ok((
            "arrangement_clip_props_get",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
            }),
        )),
        Arrangement::ClipLoopSet {
            track,
            index,
            start,
            end,
            enabled,
        } => Ok((
            "arrangement_clip_loop_set",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
                "start": require_non_negative_float("start", *start, "Use a non-negative --start.")?,
                "end": require_non_negative_float("end", *end, "Use a non-negative --end.")?,
                "enabled": parse_bool_option("enabled", enabled)?,
            }),
        )),
        Arrangement::ClipMarkerSet {
            track,
            index,
            start_marker,
            end_marker,
        } => Ok((
            "arrangement_clip_marker_set",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
                "start_marker": require_non_negative_float(
                    "start_marker",
                    *start_marker,
                    "Use a non-negative --start-marker.",
                )?,
                "end_marker": require_non_negative_float(
                    "end_marker",
                    *end_marker,
                    "Use a non-negative --end-marker.",
                )?,
            }),
        )),
        Arrangement::ClipWarpGet { track, index } => Ok((
            "arrangement_clip_warp_get",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
            }),
        )),
        Arrangement::ClipWarpSet {
            track,
            index,
            enabled,
            mode,
        } => {
            let valid_track = require_track_index(*track)?;
            let valid_index = require_clip_index(*index)?;
            let valid_enabled = parse_bool_option("enabled", enabled)?;
            let mut wire = Map::new();
            wire.insert("track".into(), json!(valid_track));
            wire.insert("index".into(), json!(valid_index));
            wire.insert("enabled".into(), json!(valid_enabled));
            if let Some(m) = mode {
                wire.insert("mode".into(), json!(m));
            }
            Ok(("arrangement_clip_warp_set", Value::Object(wire)))
        }
        Arrangement::ClipGainSet { track, index, db } => Ok((
            "arrangement_clip_gain_set",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
                "db": *db,
            }),
        )),
        Arrangement::ClipTransposeSet {
            track,
            index,
            semitones,
        } => Ok((
            "arrangement_clip_transpose_set",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
                "semitones": *semitones,
            }),
        )),
        Arrangement::ClipFileReplace {
            track,
            index,
            audio_path,
        } => Ok((
            "arrangement_clip_file_replace",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
                "audio_path": require_absolute_path(
                    "audio_path",
                    audio_path,
                    "Pass an absolute path to --audio-path.",
                )?,
            }),
        )),
        Arrangement::ClipNotesAdd {
            track,
            index,
            notes_json,
            notes_file,
        } => Ok((
            "arrangement_clip_notes_add",
            json!({
                "track": require_track_index(*track)?,
                "index": require_clip_index(*index)?,
                "notes": parse_notes_input(notes_json.as_deref(), notes_file.as_deref(), false)?,
            }),
        )),
        Arrangement::ClipNotesGet {
            track,
            index,
            start_time,
            end_time,
            pitch,
        } => {
            let valid_track = require_track_index(*track)?;
            let valid_index = require_clip_index(*index)?;
            let filters = validate_clip_note_filters(*start_time, *end_time, *pitch)?;
            Ok((
                "arrangement_clip_notes_get",
                note_filter_wire(valid_track, valid_index, None, &filters),
            ))
        }
        Arrangement::ClipNotesClear {
            track,
            index,
            start_time,
            end_time,
            pitch,
        } => {
            let valid_track = require_track_index(*track)?;
            let valid_index = require_clip_index(*index)?;
            let filters = validate_clip_note_filters(*start_time, *end_time, *pitch)?;
            Ok((
                "arrangement_clip_notes_clear",
                note_filter_wire(valid_track, valid_index, None, &filters),
            ))
        }
        Arrangement::ClipNotesReplace {
            track,
            index,
            notes_json,
            notes_file,
            start_time,
            end_time,
            pitch,
        } => {
            let valid_track = require_track_index(*track)?;
            let valid_index = require_clip_index(*index)?;
            let filters = validate_clip_note_filters(*start_time, *end_time, *pitch)?;
            let notes = parse_notes_input(notes_json.as_deref(), notes_file.as_deref(), false)?;
            Ok((
                "arrangement_clip_notes_replace",
                note_filter_wire(valid_track, valid_index, Some(notes), &filters),
            ))
        }
        Arrangement::ClipNotesImportBrowser {
            track,
            index,
            target,
            mode,
            import_length,
            import_groove,
        } => {
            let (target_uri, target_path) = match resolve_uri_or_path_target(target) {
                Ok(resolved) => resolved,
                Err(Stop::Error(mut err)) if err.message.starts_with("target must include") => {
                    err.hint = Some("Use a browser path or URI for a .alc MIDI clip item.".into());
                    return Err(Stop::Error(err));
                }
                Err(other) => return Err(other),
            };
            let valid_track = require_track_index(*track)?;
            let valid_index = require_clip_index(*index)?;
            let valid_mode = parse_import_mode(mode)?;
            let mut wire = Map::new();
            wire.insert("track".into(), json!(valid_track));
            wire.insert("index".into(), json!(valid_index));
            wire.insert("mode".into(), json!(valid_mode));
            wire.insert("import_length".into(), json!(*import_length));
            wire.insert("import_groove".into(), json!(*import_groove));
            if let Some(uri) = target_uri {
                wire.insert("target_uri".into(), json!(uri));
            }
            if let Some(path) = target_path {
                wire.insert("target_path".into(), json!(path));
            }
            Ok(("arrangement_clip_notes_import_browser", Value::Object(wire)))
        }
    }
}

pub fn execute(command: &Arrangement, runtime: &Runtime) -> Option<ExitCode> {
    execute_command(runtime, command.command_name(), command.args_json(), || {
        let mut client = runtime.client()?;
        let (remote, payload) = build_wire_call(command)?;
        executed(call(&mut client, remote, payload)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_all_22_arrangement_commands() {
        assert!(matches!(
            parse(&words("locator list")),
            Some(Arrangement::LocatorList)
        ));
        assert!(matches!(
            parse(&words("locator add 32 Chorus")),
            Some(Arrangement::LocatorAdd { time, name }) if time == 32.0 && name == "Chorus"
        ));
        assert!(matches!(
            parse(&words("locator delete 0")),
            Some(Arrangement::LocatorDelete { index: 0 })
        ));
        assert!(matches!(
            parse(&words("record start")),
            Some(Arrangement::RecordStart)
        ));
        assert!(matches!(
            parse(&words("record stop")),
            Some(Arrangement::RecordStop)
        ));
        assert!(matches!(
            parse(&words("from-session --scenes 0:24,1:48")),
            Some(Arrangement::FromSession { scenes }) if scenes == "0:24,1:48"
        ));
        assert!(matches!(
            parse(&words("clip list")),
            Some(Arrangement::ClipList { track: None })
        ));
        assert!(matches!(
            parse(&words("clip list --track 0")),
            Some(Arrangement::ClipList { track: Some(0) })
        ));
        assert!(matches!(
            parse(&words("clip create 1 --start 16 --length 8 --audio-path /tmp/loop.wav")),
            Some(Arrangement::ClipCreate { track: 1, start, length, audio_path: Some(_), .. })
                if start == 16.0 && length == 8.0
        ));
        assert!(matches!(
            parse(&words("clip delete 0 --start 0 --end 16")),
            Some(Arrangement::ClipDelete {
                track: 0,
                index: None,
                start: Some(0.0),
                end: Some(16.0),
                all: false
            })
        ));
        assert!(matches!(
            parse(&words("clip delete 0 --all")),
            Some(Arrangement::ClipDelete {
                track: 0,
                index: None,
                all: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("clip props get 0 0")),
            Some(Arrangement::ClipPropsGet { track: 0, index: 0 })
        ));
        assert!(matches!(
            parse(&words("clip loop set 0 0 --start 0 --end 16 --enabled true")),
            Some(Arrangement::ClipLoopSet { track: 0, index: 0, enabled, .. }) if enabled == "true"
        ));
        assert!(matches!(
            parse(&words(
                "clip marker set 0 0 --start-marker 0 --end-marker 16"
            )),
            Some(Arrangement::ClipMarkerSet {
                track: 0,
                index: 0,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("clip warp get 0 0")),
            Some(Arrangement::ClipWarpGet { track: 0, index: 0 })
        ));
        assert!(matches!(
            parse(&words("clip warp set 0 0 --enabled true --mode beats")),
            Some(Arrangement::ClipWarpSet { track: 0, index: 0, mode: Some(m), .. }) if m == "beats"
        ));
        assert!(matches!(
            parse(&words("clip gain set 0 0 --db -6")),
            Some(Arrangement::ClipGainSet { track: 0, index: 0, db }) if db == -6.0
        ));
        assert!(matches!(
            parse(&words("clip transpose set 0 0 --semitones -1")),
            Some(Arrangement::ClipTransposeSet {
                track: 0,
                index: 0,
                semitones: -1
            })
        ));
        assert!(matches!(
            parse(&words(
                "clip file replace 0 0 --audio-path /abs/replacement.wav"
            )),
            Some(Arrangement::ClipFileReplace {
                track: 0,
                index: 0,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("clip notes add 0 0 --notes-file ./notes.json")),
            Some(Arrangement::ClipNotesAdd {
                track: 0,
                index: 0,
                notes_file: Some(_),
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "clip notes get 0 0 --start-time 0.0 --end-time 4.0 --pitch 60"
            )),
            Some(Arrangement::ClipNotesGet {
                track: 0,
                index: 0,
                pitch: Some(60),
                ..
            })
        ));
        assert!(matches!(
            parse(&words("clip notes clear 0 0 --pitch 60")),
            Some(Arrangement::ClipNotesClear {
                track: 0,
                index: 0,
                pitch: Some(60),
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "clip notes replace 0 0 --notes-file ./notes.json --pitch 60"
            )),
            Some(Arrangement::ClipNotesReplace {
                track: 0,
                index: 0,
                pitch: Some(60),
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "clip notes import-browser 0 0 sounds/Bass.alc --mode replace --import-length --no-import-groove"
            )),
            Some(Arrangement::ClipNotesImportBrowser {
                track: 0,
                index: 0,
                import_length: true,
                import_groove: false,
                ..
            })
        ));
    }

    #[test]
    fn parse_declines_pattern_help_and_usage_errors() {
        assert!(matches!(
            parse(&words("clip create 0 --start 0 --length 4 --pattern c3")),
            Some(Arrangement::ClipCreate {
                track: 0,
                pattern: Some(_),
                ..
            })
        ));
        for line in [
            "",
            "--help",
            "clip create 0 --start 0 --length 4 --help",
            "clip props get -1 0",
            "from-session --scenes",
            "locator list extra",
            "clip delete 0 --all --all",
            "clip notes import-browser 0 0 target --import-length --no-import-length",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
        // Empty --scenes falls back so Python raises its uncaught AppError.
        assert!(parse(&["from-session".into(), "--scenes".into(), "   ".into()]).is_none());
        // Negative positional after `--` is accepted for runtime validation.
        assert!(matches!(
            parse(&words("clip props get -- -1 0")),
            Some(Arrangement::ClipPropsGet {
                track: -1,
                index: 0
            })
        ));
    }

    #[test]
    fn scene_duration_and_wire_validators_match_python() {
        let parsed = parse_arrangement_scene_durations(" 0 : 24 , 1 : 48.5 ")
            .ok()
            .unwrap();
        assert_eq!(
            parsed,
            vec![
                json!({"scene": 0, "duration_beats": 24.0}),
                json!({"scene": 1, "duration_beats": 48.5}),
            ]
        );
        for (bad, expected_msg) in [
            ("0:24,", "--scenes contains an empty entry"),
            ("0", "Invalid scene:duration pair in --scenes: '0'"),
            ("abc:24", "scene index must be an integer, got 'abc'"),
            ("-1:24", "scene index must be >= 0, got -1"),
            ("0:abc", "duration must be numeric, got 'abc'"),
            ("0:0", "duration must be > 0, got 0.0"),
        ] {
            match parse_arrangement_scene_durations(bad) {
                Err(Stop::Error(err)) => assert_eq!(err.message, expected_msg),
                _ => panic!("expected error for {bad}"),
            }
        }
        assert!(matches!(parse_bool_option("enabled", "ON"), Ok(true)));
        assert!(matches!(
            parse_bool_option("enabled", "maybe"),
            Err(Stop::Error(err)) if err.message == "enabled must be true or false, got 'maybe'"
        ));
        assert!(matches!(
            build_wire_call(&Arrangement::ClipNotesImportBrowser {
                track: 0,
                index: 0,
                target: "plain".into(),
                mode: "replace".into(),
                import_length: false,
                import_groove: false,
            }),
            Err(Stop::Error(err)) if err.hint.as_deref() == Some("Use a browser path or URI for a .alc MIDI clip item.")
        ));
    }
}
