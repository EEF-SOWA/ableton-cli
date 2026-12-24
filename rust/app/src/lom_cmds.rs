//! The `lom`, `arrange`, `clip-edit`, `rack`, `view`, and `record` command groups,
//! as in `commands/lom.py` and `client/_client_lom.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::remote::{
    call, executed, parse_bool_arg, parse_float_arg, parse_int_arg, parse_signed_float_arg,
    parse_value_options,
};
use crate::runtime::{Runtime, execute_command};

#[derive(Clone, Debug, Default)]
pub struct LomTargetOpts {
    pub track: Option<i64>,
    pub clip: Option<i64>,
    pub scene: Option<i64>,
    pub device_track: Option<i64>,
    pub device: Option<i64>,
    pub chain: Option<i64>,
    pub note: Option<i64>,
    pub parameter: Option<i64>,
    pub index: Option<i64>,
}

impl LomTargetOpts {
    fn to_map(&self, kind: &str) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("kind".into(), json!(kind));
        map.insert("track".into(), json!(self.track));
        map.insert("clip".into(), json!(self.clip));
        map.insert("scene".into(), json!(self.scene));
        map.insert(
            "track_ref".into(),
            self.device_track
                .map(|i| json!({ "mode": "index", "index": i }))
                .unwrap_or(Value::Null),
        );
        map.insert(
            "device_ref".into(),
            self.device
                .map(|i| json!({ "mode": "index", "index": i }))
                .unwrap_or(Value::Null),
        );
        map.insert("chain".into(), json!(self.chain));
        map.insert("note".into(), json!(self.note));
        map.insert("parameter".into(), json!(self.parameter));
        map.insert("index".into(), json!(self.index));
        map
    }
}

pub enum LomGroup {
    LomGet {
        kind: String,
        target: LomTargetOpts,
    },
    LomDescribe {
        kind: String,
        target: LomTargetOpts,
    },
    LomSet {
        kind: String,
        prop: String,
        value: Value,
        target: LomTargetOpts,
    },
    LomCall {
        kind: String,
        method: String,
        args: Vec<Value>,
        target: LomTargetOpts,
    },
    LomQuery {
        kind: String,
        method: String,
        args: Vec<Value>,
        target: LomTargetOpts,
    },
    ArrangeDuplicateTrack(i64),
    ArrangeDuplicateScene(i64),
    ArrangeStopTrack(i64),
    ArrangeClipToArrangement {
        track: i64,
        clip: i64,
        time: f64,
    },
    ArrangeCueJump(String),
    ArrangeJumpBy(f64),
    ArrangeReenableAutomation,
    ClipEditDuplicateLoop {
        track: i64,
        clip: i64,
    },
    ClipEditCrop {
        track: i64,
        clip: i64,
    },
    RackChainInsert {
        track: i64,
        device: i64,
        index: Option<i64>,
    },
    RackVariation {
        track: i64,
        device: i64,
        action: String,
        index: Option<i64>,
    },
    RackRandomize {
        track: i64,
        device: i64,
    },
    RackParamReset {
        track: i64,
        device: i64,
        parameter: i64,
    },
    ViewSelect {
        track: Option<i64>,
        scene: Option<i64>,
        clip: Option<i64>,
        device: Option<i64>,
    },
    ViewShow(String),
    ViewFollow(bool),
    RecordStatus,
    RecordSet {
        session_record: Option<bool>,
        arrangement_overdub: Option<bool>,
        punch_in: Option<bool>,
        punch_out: Option<bool>,
        count_in: Option<i64>,
    },
    RecordCaptureMidi,
}

fn is_simple_json_number(val: &Value) -> bool {
    match val {
        Value::Number(num) => {
            if let Some(i) = num.as_i64() {
                i.abs() < 1_000_000_000_000_000
            } else if let Some(f) = num.as_f64() {
                f == 0.0 || (1e-4..1e15).contains(&f.abs())
            } else {
                false
            }
        }
        Value::Array(items) => items.iter().all(is_simple_json_number),
        Value::Object(map) => map.values().all(is_simple_json_number),
        _ => true,
    }
}

/// `_parse_value` in `lom.py`: parses JSON literals into typed values, falling back to the
/// original for non-standard JSON floats (`NaN`/`Infinity`) and keeping non-JSON text as string.
fn parse_lom_json_value(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if matches!(trimmed, "NaN" | "Infinity" | "-Infinity") {
        return None;
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(val) if is_simple_json_number(&val) => Some(val),
        Ok(_) => None,
        Err(_) => Some(Value::String(raw.to_string())),
    }
}

fn parse_lom_args(args: &[String], ignore_unknown: bool) -> Option<(LomTargetOpts, Vec<String>)> {
    let mut target = LomTargetOpts::default();
    let mut positionals = Vec::new();
    let mut iter = args.iter();
    let mut after_double_dash = false;

    while let Some(token) = iter.next() {
        if after_double_dash {
            positionals.push(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        if token == "--help" || token == "-h" {
            return None;
        }
        if !token.starts_with('-') || token == "-" {
            positionals.push(token.clone());
            continue;
        }

        let (name, inline) = match token.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (token.as_str(), None),
        };

        let slot = match name {
            "--track" => &mut target.track,
            "--clip" => &mut target.clip,
            "--scene" => &mut target.scene,
            "--device-track" => &mut target.device_track,
            "--device" => &mut target.device,
            "--chain" => &mut target.chain,
            "--note" => &mut target.note,
            "--parameter" => &mut target.parameter,
            "--index" => &mut target.index,
            _ if ignore_unknown => {
                positionals.push(token.clone());
                continue;
            }
            _ => return None,
        };
        if slot.is_some() {
            return None;
        }
        let raw_val = match inline {
            Some(v) => v,
            None => iter.next()?.as_str(),
        };
        *slot = Some(parse_int_arg(raw_val, true)?);
    }

    Some((target, positionals))
}

pub fn parse_lom(args: &[String]) -> Option<LomGroup> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "get" => {
            let (target, pos) = parse_lom_args(rest, false)?;
            let [kind] = pos.as_slice() else {
                return None;
            };
            Some(LomGroup::LomGet {
                kind: kind.clone(),
                target,
            })
        }
        "describe" => {
            let (target, pos) = parse_lom_args(rest, false)?;
            let [kind] = pos.as_slice() else {
                return None;
            };
            Some(LomGroup::LomDescribe {
                kind: kind.clone(),
                target,
            })
        }
        "set" => {
            let (target, pos) = parse_lom_args(rest, true)?;
            let [kind, prop, raw_val] = pos.as_slice() else {
                return None;
            };
            Some(LomGroup::LomSet {
                kind: kind.clone(),
                prop: prop.clone(),
                value: parse_lom_json_value(raw_val)?,
                target,
            })
        }
        "call" | "query" => {
            let (target, pos) = parse_lom_args(rest, true)?;
            let (kind, tail) = pos.split_first()?;
            let (method, extra) = tail.split_first()?;
            let parsed_args: Vec<Value> = extra
                .iter()
                .map(|a| parse_lom_json_value(a))
                .collect::<Option<_>>()?;
            if sub == "call" {
                Some(LomGroup::LomCall {
                    kind: kind.clone(),
                    method: method.clone(),
                    args: parsed_args,
                    target,
                })
            } else {
                Some(LomGroup::LomQuery {
                    kind: kind.clone(),
                    method: method.clone(),
                    args: parsed_args,
                    target,
                })
            }
        }
        _ => None,
    }
}

pub fn parse_arrange(args: &[String]) -> Option<LomGroup> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["duplicate-track", track] => {
            parse_int_arg(track, false).map(LomGroup::ArrangeDuplicateTrack)
        }
        ["duplicate-scene", scene] => {
            parse_int_arg(scene, false).map(LomGroup::ArrangeDuplicateScene)
        }
        ["stop-track", track] => parse_int_arg(track, false).map(LomGroup::ArrangeStopTrack),
        ["clip-to-arrangement", track, clip, time] => Some(LomGroup::ArrangeClipToArrangement {
            track: parse_int_arg(track, false)?,
            clip: parse_int_arg(clip, false)?,
            time: parse_float_arg(time)?,
        }),
        ["clip-to-arrangement", track, clip, "--", time] => {
            Some(LomGroup::ArrangeClipToArrangement {
                track: parse_int_arg(track, false)?,
                clip: parse_int_arg(clip, false)?,
                time: parse_signed_float_arg(time)?,
            })
        }
        ["cue-jump", direction] if !crate::remote::is_option_like(direction) => {
            Some(LomGroup::ArrangeCueJump(direction.to_string()))
        }
        ["jump-by", beats] if !matches!(beats, "--help" | "-h") => {
            parse_signed_float_arg(beats).map(LomGroup::ArrangeJumpBy)
        }
        ["reenable-automation"] => Some(LomGroup::ArrangeReenableAutomation),
        _ => None,
    }
}

pub fn parse_clip_edit(args: &[String]) -> Option<LomGroup> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["duplicate-loop", track, clip] => Some(LomGroup::ClipEditDuplicateLoop {
            track: parse_int_arg(track, false)?,
            clip: parse_int_arg(clip, false)?,
        }),
        ["crop", track, clip] => Some(LomGroup::ClipEditCrop {
            track: parse_int_arg(track, false)?,
            clip: parse_int_arg(clip, false)?,
        }),
        _ => None,
    }
}

/// The `--index` value and the positionals, which start with `-` only after `--`.
fn parse_rack_index_and_pos(args: &[String]) -> Option<(Option<i64>, Vec<String>)> {
    let mut index: Option<i64> = None;
    let mut pos = Vec::new();
    let mut iter = args.iter();
    let mut after_dd = false;
    while let Some(token) = iter.next() {
        if after_dd {
            pos.push(token.clone());
            continue;
        }
        if token == "--" {
            after_dd = true;
            continue;
        }
        if !token.starts_with('-') {
            pos.push(token.clone());
            continue;
        }
        let (name, inline) = match token.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (token.as_str(), None),
        };
        if name != "--index" || index.is_some() {
            return None;
        }
        let val = match inline {
            Some(v) => v,
            None => iter.next()?.as_str(),
        };
        index = Some(parse_int_arg(val, true)?);
    }
    Some((index, pos))
}

pub fn parse_rack(args: &[String]) -> Option<LomGroup> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "chain-insert" => {
            let (index, pos) = parse_rack_index_and_pos(rest)?;
            let [track, device] = pos.as_slice() else {
                return None;
            };
            Some(LomGroup::RackChainInsert {
                track: parse_int_arg(track, true)?,
                device: parse_int_arg(device, true)?,
                index,
            })
        }
        "variation" => {
            let (index, pos) = parse_rack_index_and_pos(rest)?;
            let [track, device, action] = pos.as_slice() else {
                return None;
            };
            Some(LomGroup::RackVariation {
                track: parse_int_arg(track, true)?,
                device: parse_int_arg(device, true)?,
                action: action.clone(),
                index,
            })
        }
        "randomize" => {
            let [track, device] = rest else {
                return None;
            };
            Some(LomGroup::RackRandomize {
                track: parse_int_arg(track, false)?,
                device: parse_int_arg(device, false)?,
            })
        }
        "param-reset" => {
            let [track, device, parameter] = rest else {
                return None;
            };
            Some(LomGroup::RackParamReset {
                track: parse_int_arg(track, false)?,
                device: parse_int_arg(device, false)?,
                parameter: parse_int_arg(parameter, false)?,
            })
        }
        _ => None,
    }
}

pub fn parse_view(args: &[String]) -> Option<LomGroup> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["select", ..] => {
            let mut vals =
                parse_value_options(&args[1..], &["--track", "--scene", "--clip", "--device"])?;
            let opt_int = |v: Option<String>| -> Option<Option<i64>> {
                v.map(|s| parse_int_arg(&s, true).ok_or(()))
                    .transpose()
                    .ok()
            };
            let device = opt_int(vals.pop()?)?;
            let clip = opt_int(vals.pop()?)?;
            let scene = opt_int(vals.pop()?)?;
            let track = opt_int(vals.pop()?)?;
            Some(LomGroup::ViewSelect {
                track,
                scene,
                clip,
                device,
            })
        }
        ["show", view] if !crate::remote::is_option_like(view) => {
            Some(LomGroup::ViewShow(view.to_string()))
        }
        ["follow", enabled] => parse_bool_arg(enabled).map(LomGroup::ViewFollow),
        _ => None,
    }
}

fn parse_record_set(args: &[String]) -> Option<LomGroup> {
    let mut session_record = None;
    let mut arrangement_overdub = None;
    let mut punch_in = None;
    let mut punch_out = None;
    let mut count_in = None;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = match token.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (token.as_str(), None),
        };
        match (name, inline) {
            ("--session-record", None) => {
                if session_record.is_some() {
                    return None;
                }
                session_record = Some(true);
            }
            ("--no-session-record", None) => {
                if session_record.is_some() {
                    return None;
                }
                session_record = Some(false);
            }
            ("--overdub", None) => {
                if arrangement_overdub.is_some() {
                    return None;
                }
                arrangement_overdub = Some(true);
            }
            ("--no-overdub", None) => {
                if arrangement_overdub.is_some() {
                    return None;
                }
                arrangement_overdub = Some(false);
            }
            ("--punch-in", None) => {
                if punch_in.is_some() {
                    return None;
                }
                punch_in = Some(true);
            }
            ("--no-punch-in", None) => {
                if punch_in.is_some() {
                    return None;
                }
                punch_in = Some(false);
            }
            ("--punch-out", None) => {
                if punch_out.is_some() {
                    return None;
                }
                punch_out = Some(true);
            }
            ("--no-punch-out", None) => {
                if punch_out.is_some() {
                    return None;
                }
                punch_out = Some(false);
            }
            ("--count-in", _) => {
                if count_in.is_some() {
                    return None;
                }
                let val = match inline {
                    Some(v) => v,
                    None => iter.next()?.as_str(),
                };
                count_in = Some(parse_int_arg(val, true)?);
            }
            _ => return None,
        }
    }

    Some(LomGroup::RecordSet {
        session_record,
        arrangement_overdub,
        punch_in,
        punch_out,
        count_in,
    })
}

pub fn parse_record(args: &[String]) -> Option<LomGroup> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["status"] => Some(LomGroup::RecordStatus),
        ["set", ..] => parse_record_set(&args[1..]),
        ["capture-midi"] => Some(LomGroup::RecordCaptureMidi),
        _ => None,
    }
}

fn index_ref(index: i64) -> Value {
    json!({ "mode": "index", "index": index })
}

pub fn execute(command: &LomGroup, runtime: &Runtime) -> Option<ExitCode> {
    let (cmd_name, args, remote_name, payload) = match command {
        LomGroup::LomGet { kind, target } => {
            let map = target.to_map(kind);
            (
                "lom get",
                Value::Object(map.clone()),
                "lom_get",
                Value::Object(map),
            )
        }
        LomGroup::LomDescribe { kind, target } => {
            let map = target.to_map(kind);
            (
                "lom describe",
                Value::Object(map.clone()),
                "lom_describe",
                Value::Object(map),
            )
        }
        LomGroup::LomSet {
            kind,
            prop,
            value,
            target,
        } => {
            let mut map = target.to_map(kind);
            map.insert("prop".into(), json!(prop));
            map.insert("value".into(), value.clone());
            (
                "lom set",
                Value::Object(map.clone()),
                "lom_set",
                Value::Object(map),
            )
        }
        LomGroup::LomCall {
            kind,
            method,
            args,
            target,
        } => {
            let mut map = target.to_map(kind);
            map.insert("method".into(), json!(method));
            map.insert("args".into(), Value::Array(args.clone()));
            (
                "lom call",
                Value::Object(map.clone()),
                "lom_call",
                Value::Object(map),
            )
        }
        LomGroup::LomQuery {
            kind,
            method,
            args,
            target,
        } => {
            let mut map = target.to_map(kind);
            map.insert("method".into(), json!(method));
            map.insert("args".into(), Value::Array(args.clone()));
            (
                "lom query",
                Value::Object(map.clone()),
                "lom_query",
                Value::Object(map),
            )
        }
        LomGroup::ArrangeDuplicateTrack(track) => (
            "arrange duplicate-track",
            json!({ "track": track }),
            "tracks_duplicate",
            json!({ "track": track }),
        ),
        LomGroup::ArrangeDuplicateScene(scene) => (
            "arrange duplicate-scene",
            json!({ "scene": scene }),
            "scenes_duplicate",
            json!({ "scene": scene }),
        ),
        LomGroup::ArrangeStopTrack(track) => (
            "arrange stop-track",
            json!({ "track": track }),
            "track_stop_clips",
            json!({ "track": track }),
        ),
        LomGroup::ArrangeClipToArrangement { track, clip, time } => (
            "arrange clip-to-arrangement",
            json!({ "track": track, "clip": clip, "time": time }),
            "track_clip_to_arrangement",
            json!({ "track": track, "clip": clip, "time": time }),
        ),
        LomGroup::ArrangeCueJump(direction) => (
            "arrange cue-jump",
            json!({ "direction": direction }),
            "cue_jump",
            json!({ "direction": direction }),
        ),
        LomGroup::ArrangeJumpBy(beats) => (
            "arrange jump-by",
            json!({ "beats": beats }),
            "song_jump_by",
            json!({ "beats": beats }),
        ),
        LomGroup::ArrangeReenableAutomation => (
            "arrange reenable-automation",
            json!({}),
            "song_reenable_automation",
            json!({}),
        ),
        LomGroup::ClipEditDuplicateLoop { track, clip } => (
            "clip-edit duplicate-loop",
            json!({ "track": track, "clip": clip }),
            "clip_duplicate_loop",
            json!({ "track": track, "clip": clip }),
        ),
        LomGroup::ClipEditCrop { track, clip } => (
            "clip-edit crop",
            json!({ "track": track, "clip": clip }),
            "clip_crop",
            json!({ "track": track, "clip": clip }),
        ),
        LomGroup::RackChainInsert {
            track,
            device,
            index,
        } => (
            "rack chain-insert",
            json!({ "track": track, "device": device, "index": index }),
            "chain_insert",
            json!({
                "track_ref": index_ref(*track),
                "device_ref": index_ref(*device),
                "index": index,
            }),
        ),
        LomGroup::RackVariation {
            track,
            device,
            action,
            index,
        } => (
            "rack variation",
            json!({ "track": track, "device": device, "action": action, "index": index }),
            "rack_variation",
            json!({
                "track_ref": index_ref(*track),
                "device_ref": index_ref(*device),
                "action": action,
                "index": index,
            }),
        ),
        LomGroup::RackRandomize { track, device } => (
            "rack randomize",
            json!({ "track": track, "device": device }),
            "rack_macros_randomize",
            json!({
                "track_ref": index_ref(*track),
                "device_ref": index_ref(*device),
            }),
        ),
        LomGroup::RackParamReset {
            track,
            device,
            parameter,
        } => (
            "rack param-reset",
            json!({ "track": track, "device": device, "parameter": parameter }),
            "device_parameter_reset",
            json!({
                "track_ref": index_ref(*track),
                "device_ref": index_ref(*device),
                "parameter_ref": index_ref(*parameter),
            }),
        ),
        LomGroup::ViewSelect {
            track,
            scene,
            clip,
            device,
        } => {
            let obj = json!({
                "track_ref": track.map(index_ref),
                "scene": scene,
                "clip": clip,
                "device_ref": device.map(index_ref),
            });
            ("view select", obj.clone(), "view_select", obj)
        }
        LomGroup::ViewShow(view) => (
            "view show",
            json!({ "view": view }),
            "view_show",
            json!({ "view": view }),
        ),
        LomGroup::ViewFollow(enabled) => (
            "view follow",
            json!({ "enabled": enabled }),
            "view_follow_set",
            json!({ "enabled": enabled }),
        ),
        LomGroup::RecordStatus => ("record status", json!({}), "record_state_get", json!({})),
        LomGroup::RecordSet {
            session_record,
            arrangement_overdub,
            punch_in,
            punch_out,
            count_in,
        } => {
            let mut given = Map::new();
            if let Some(v) = session_record {
                given.insert("session_record".into(), json!(v));
            }
            if let Some(v) = arrangement_overdub {
                given.insert("arrangement_overdub".into(), json!(v));
            }
            if let Some(v) = punch_in {
                given.insert("punch_in".into(), json!(v));
            }
            if let Some(v) = punch_out {
                given.insert("punch_out".into(), json!(v));
            }
            if let Some(v) = count_in {
                given.insert("count_in".into(), json!(v));
            }
            let val = Value::Object(given);
            ("record set", val.clone(), "record_set", val)
        }
        LomGroup::RecordCaptureMidi => {
            ("record capture-midi", json!({}), "capture_midi", json!({}))
        }
    };

    execute_command(runtime, cmd_name, args, || {
        let mut client = runtime.client()?;
        executed(call(&mut client, remote_name, payload)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_lom_covers_get_set_call_query_describe() {
        assert!(matches!(
            parse_lom(&words("get device --device-track 1 --device 0")),
            Some(LomGroup::LomGet { ref kind, ref target }) if kind == "device" && target.device_track == Some(1) && target.device == Some(0)
        ));
        assert!(matches!(
            parse_lom(&words("set song loop_length -8")),
            Some(LomGroup::LomSet { ref kind, ref prop, ref value, .. }) if kind == "song" && prop == "loop_length" && *value == json!(-8)
        ));
        assert!(matches!(
            parse_lom(&words("call clip duplicate_notes_by_id [3,4] 8 12 --track 0 --clip 1")),
            Some(LomGroup::LomCall { ref args, .. }) if args.len() == 3 && args[0] == json!([3, 4])
        ));
        assert!(matches!(
            parse_lom(&words("query application get_version_string")),
            Some(LomGroup::LomQuery { ref args, .. }) if args.is_empty()
        ));
        assert!(parse_lom(&words("get song --help")).is_none());
        assert!(parse_lom(&words("set song p NaN")).is_none());
    }

    #[test]
    fn parse_sibling_groups_match_documented_forms() {
        assert!(matches!(
            parse_arrange(&words("jump-by -4")),
            Some(LomGroup::ArrangeJumpBy(b)) if b == -4.0
        ));
        assert!(matches!(
            parse_clip_edit(&words("crop 0 1")),
            Some(LomGroup::ClipEditCrop { track: 0, clip: 1 })
        ));
        assert!(matches!(
            parse_rack(&words("chain-insert 1 0 --index 0")),
            Some(LomGroup::RackChainInsert {
                track: 1,
                device: 0,
                index: Some(0)
            })
        ));
        assert!(matches!(
            parse_view(&words("select --track 0 --clip 2")),
            Some(LomGroup::ViewSelect {
                track: Some(0),
                clip: Some(2),
                ..
            })
        ));
        assert!(matches!(
            parse_record(&words("set --no-overdub --count-in 2")),
            Some(LomGroup::RecordSet {
                arrangement_overdub: Some(false),
                count_in: Some(2),
                ..
            })
        ));
    }
}
