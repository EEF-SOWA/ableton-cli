//! The `track` command group, as in `commands/track.py`, `_track_facets.py`,
//! `_track_send_commands.py`, `_track_routing_commands.py`, and `_meter_commands.py`.

use std::process::ExitCode;

use serde_json::{Value, json};

use crate::pystr::{self, IntParse};
use crate::refs::{RefParseSpec, TrackRefOpts, build_track_ref, parse_ref_args};
use crate::remote::{
    call, executed, parse_bool_arg, parse_int_arg, parse_signed_float_arg,
    require_non_empty_string, require_pan_value, require_volume_value, sample_meter,
};
use crate::runtime::{Runtime, execute_command_resolved};

const TRACK_NAME_HINT: &str = "Pass a non-empty track name.";
const ROUTING_TYPE_HINT: &str = "Use one of the exact routing types returned by track routing get.";
const ROUTING_CHANNEL_HINT: &str =
    "Use one of the exact routing channels returned by track routing get.";

#[derive(Clone, Copy)]
pub enum FacetKind {
    Volume,
    Panning,
    Mute,
    Solo,
    Arm,
    Name,
}

#[derive(Clone)]
pub enum FacetValue {
    Float(f64),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Copy)]
pub enum RoutingDir {
    Input,
    Output,
}

pub enum Track {
    Info(TrackRefOpts),
    FacetGet {
        command: &'static str,
        method: &'static str,
        track: TrackRefOpts,
    },
    FacetSet {
        kind: FacetKind,
        value: FacetValue,
        track: TrackRefOpts,
    },
    SendGet {
        send: i64,
        track: TrackRefOpts,
    },
    SendSet {
        send: i64,
        value: f64,
        track: TrackRefOpts,
    },
    RoutingGet {
        dir: RoutingDir,
        track: TrackRefOpts,
    },
    RoutingSet {
        dir: RoutingDir,
        routing_type: String,
        routing_channel: Option<String>,
        track: TrackRefOpts,
    },
    MeterGet {
        track: TrackRefOpts,
        samples: i64,
        interval_ms: i64,
    },
}

fn track_ref_spec(expected_positionals: usize) -> RefParseSpec {
    RefParseSpec {
        allow_track: true,
        allow_device: false,
        allow_selected_device: false,
        allow_parameter_full: false,
        allow_parameter_key: false,
        expected_positionals,
    }
}

fn apply_track_option<'a>(
    track: &mut TrackRefOpts,
    name: &str,
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<bool> {
    let take_val = |iter: &mut std::slice::Iter<'a, String>| -> Option<&'a str> {
        match inline {
            Some(v) => Some(v),
            None => iter.next().map(String::as_str),
        }
    };
    match name {
        "--track-index" => {
            if track.track_index.is_some() {
                return None;
            }
            track.track_index = Some(parse_int_arg(take_val(iter)?, true)?);
            Some(true)
        }
        "--track-name" => {
            if track.track_name.is_some() {
                return None;
            }
            track.track_name = Some(take_val(iter)?.to_string());
            Some(true)
        }
        "--selected-track" => {
            if inline.is_some() || track.selected_track {
                return None;
            }
            track.selected_track = true;
            Some(true)
        }
        "--track-query" => {
            if track.track_query.is_some() {
                return None;
            }
            track.track_query = Some(take_val(iter)?.to_string());
            Some(true)
        }
        "--track-ref" => {
            if track.track_ref.is_some() {
                return None;
            }
            track.track_ref = Some(take_val(iter)?.to_string());
            Some(true)
        }
        _ => Some(false),
    }
}

fn split_flag(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((n, v)) if n.starts_with("--") => (n, Some(v)),
        _ => (token, None),
    }
}

fn parse_routing_set(dir: RoutingDir, rest: &[String]) -> Option<Track> {
    let mut track = TrackRefOpts::default();
    let mut routing_type: Option<String> = None;
    let mut routing_channel: Option<String> = None;
    let mut iter = rest.iter();

    while let Some(token) = iter.next() {
        if !token.starts_with('-') {
            return None;
        }
        let (name, inline) = split_flag(token);
        if apply_track_option(&mut track, name, inline, &mut iter)? {
            continue;
        }
        let val = match inline {
            Some(v) => v,
            None => iter.next()?.as_str(),
        };
        match name {
            "--type" if routing_type.is_none() => routing_type = Some(val.to_string()),
            "--channel" if routing_channel.is_none() => routing_channel = Some(val.to_string()),
            _ => return None,
        }
    }

    Some(Track::RoutingSet {
        dir,
        routing_type: routing_type?,
        routing_channel,
        track,
    })
}

fn parse_meter_get(rest: &[String]) -> Option<Track> {
    let mut track = TrackRefOpts::default();
    let mut samples: Option<i64> = None;
    let mut interval_ms: Option<i64> = None;
    let mut iter = rest.iter();

    while let Some(token) = iter.next() {
        if !token.starts_with('-') {
            return None;
        }
        let (name, inline) = split_flag(token);
        if apply_track_option(&mut track, name, inline, &mut iter)? {
            continue;
        }
        let val = match inline {
            Some(v) => v,
            None => iter.next()?.as_str(),
        };
        let IntParse::Value(number) = pystr::parse_int(val) else {
            return None;
        };
        match name {
            "--samples" if samples.is_none() => samples = Some(number),
            "--interval-ms" if interval_ms.is_none() => interval_ms = Some(number),
            _ => return None,
        }
    }

    Some(Track::MeterGet {
        track,
        samples: samples.unwrap_or(1),
        interval_ms: interval_ms.unwrap_or(50),
    })
}

pub fn parse(args: &[String]) -> Option<Track> {
    let head = args.first()?.as_str();
    let tail = &args[1..];
    match head {
        "info" => {
            let parsed = parse_ref_args(tail, track_ref_spec(0))?;
            Some(Track::Info(parsed.track))
        }
        "volume" | "panning" | "mute" | "solo" | "arm" | "name" => {
            let sub = tail.first()?.as_str();
            let rest = &tail[1..];
            match (head, sub) {
                ("volume", "get") => Some(Track::FacetGet {
                    command: "track volume get",
                    method: "track_volume_get",
                    track: parse_ref_args(rest, track_ref_spec(0))?.track,
                }),
                ("panning", "get") => Some(Track::FacetGet {
                    command: "track panning get",
                    method: "track_panning_get",
                    track: parse_ref_args(rest, track_ref_spec(0))?.track,
                }),
                ("mute", "get") => Some(Track::FacetGet {
                    command: "track mute get",
                    method: "track_mute_get",
                    track: parse_ref_args(rest, track_ref_spec(0))?.track,
                }),
                ("solo", "get") => Some(Track::FacetGet {
                    command: "track solo get",
                    method: "track_solo_get",
                    track: parse_ref_args(rest, track_ref_spec(0))?.track,
                }),
                ("arm", "get") => Some(Track::FacetGet {
                    command: "track arm get",
                    method: "track_arm_get",
                    track: parse_ref_args(rest, track_ref_spec(0))?.track,
                }),
                (_, "set") => {
                    let parsed = parse_ref_args(rest, track_ref_spec(1))?;
                    let raw = &parsed.positionals[0];
                    let (kind, value) = match head {
                        "volume" => (
                            FacetKind::Volume,
                            FacetValue::Float(parse_signed_float_arg(raw)?),
                        ),
                        "panning" => (
                            FacetKind::Panning,
                            FacetValue::Float(parse_signed_float_arg(raw)?),
                        ),
                        "mute" => (FacetKind::Mute, FacetValue::Bool(parse_bool_arg(raw)?)),
                        "solo" => (FacetKind::Solo, FacetValue::Bool(parse_bool_arg(raw)?)),
                        "arm" => (FacetKind::Arm, FacetValue::Bool(parse_bool_arg(raw)?)),
                        "name" => (FacetKind::Name, FacetValue::Text(raw.clone())),
                        _ => return None,
                    };
                    Some(Track::FacetSet {
                        kind,
                        value,
                        track: parsed.track,
                    })
                }
                _ => None,
            }
        }
        "send" => {
            let sub = tail.first()?.as_str();
            let rest = &tail[1..];
            match sub {
                "get" => {
                    let parsed = parse_ref_args(rest, track_ref_spec(1))?;
                    let send = parse_int_arg(&parsed.positionals[0], true)?;
                    // `_track_send_commands.py` validates `send` outside `execute_command`; keep uncaught errors on the original.
                    if send < 0 {
                        return None;
                    }
                    Some(Track::SendGet {
                        send,
                        track: parsed.track,
                    })
                }
                "set" => {
                    let parsed = parse_ref_args(rest, track_ref_spec(2))?;
                    let send = parse_int_arg(&parsed.positionals[0], true)?;
                    let value = parse_signed_float_arg(&parsed.positionals[1])?;
                    // `_track_send_commands.py` validates `send` and `value` outside `execute_command`.
                    if send < 0 || !(0.0..=1.0).contains(&value) {
                        return None;
                    }
                    Some(Track::SendSet {
                        send,
                        value,
                        track: parsed.track,
                    })
                }
                _ => None,
            }
        }
        "routing" => {
            let dir = match tail.first()?.as_str() {
                "input" => RoutingDir::Input,
                "output" => RoutingDir::Output,
                _ => return None,
            };
            let sub = tail.get(1)?.as_str();
            let rest = &tail[2..];
            match sub {
                "get" => Some(Track::RoutingGet {
                    dir,
                    track: parse_ref_args(rest, track_ref_spec(0))?.track,
                }),
                "set" => parse_routing_set(dir, rest),
                _ => None,
            }
        }
        "meter" if tail.first().map(String::as_str) == Some("get") => parse_meter_get(&tail[1..]),
        _ => None,
    }
}

impl FacetKind {
    fn set_command_and_method(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Volume => ("track volume set", "track_volume_set", "value"),
            Self::Panning => ("track panning set", "track_panning_set", "value"),
            Self::Mute => ("track mute set", "track_mute_set", "value"),
            Self::Solo => ("track solo set", "track_solo_set", "value"),
            Self::Arm => ("track arm set", "track_arm_set", "value"),
            Self::Name => ("track name set", "set_track_name", "name"),
        }
    }
}

impl FacetValue {
    fn to_json(&self) -> Value {
        match self {
            Self::Float(v) => json!(v),
            Self::Bool(v) => json!(v),
            Self::Text(v) => json!(v),
        }
    }
}

pub fn execute(command: &Track, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        Track::Info(track) => execute_command_resolved(
            runtime,
            "track info",
            json!({ "track_ref": null }),
            || Ok(json!({ "track_ref": build_track_ref(track)? })),
            |resolved| {
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "get_track_info",
                    json!({ "track_ref": resolved["track_ref"] }),
                )?)
            },
        ),
        Track::FacetGet {
            command,
            method,
            track,
        } => execute_command_resolved(
            runtime,
            command,
            json!({ "track_ref": null }),
            || Ok(json!({ "track_ref": build_track_ref(track)? })),
            |resolved| {
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    method,
                    json!({ "track_ref": resolved["track_ref"] }),
                )?)
            },
        ),
        Track::FacetSet { kind, value, track } => {
            let (cmd_name, method, arg_key) = kind.set_command_and_method();
            let raw_val = value.to_json();
            execute_command_resolved(
                runtime,
                cmd_name,
                json!({ "track_ref": null, arg_key: raw_val }),
                || Ok(json!({ "track_ref": build_track_ref(track)?, arg_key: raw_val })),
                |resolved| {
                    let valid_val = match (kind, value) {
                        (FacetKind::Volume, FacetValue::Float(v)) => {
                            json!(require_volume_value(*v)?)
                        }
                        (FacetKind::Panning, FacetValue::Float(v)) => {
                            json!(require_pan_value(*v)?)
                        }
                        (FacetKind::Name, FacetValue::Text(s)) => {
                            json!(require_non_empty_string("name", s, TRACK_NAME_HINT)?)
                        }
                        _ => value.to_json(),
                    };
                    let mut client = runtime.client()?;
                    executed(call(
                        &mut client,
                        method,
                        json!({ "track_ref": resolved["track_ref"], arg_key: valid_val }),
                    )?)
                },
            )
        }
        Track::SendGet { send, track } => execute_command_resolved(
            runtime,
            "track send get",
            json!({ "track_ref": null, "send": send }),
            || Ok(json!({ "track_ref": build_track_ref(track)?, "send": send })),
            |resolved| {
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "track_send_get",
                    json!({ "track_ref": resolved["track_ref"], "send": send }),
                )?)
            },
        ),
        Track::SendSet { send, value, track } => execute_command_resolved(
            runtime,
            "track send set",
            json!({ "track_ref": null, "send": send, "value": value }),
            || Ok(json!({ "track_ref": build_track_ref(track)?, "send": send, "value": value })),
            |resolved| {
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "track_send_set",
                    json!({ "track_ref": resolved["track_ref"], "send": send, "value": value }),
                )?)
            },
        ),
        Track::RoutingGet { dir, track } => {
            let (cmd_name, method) = match dir {
                RoutingDir::Input => ("track routing input get", "track_routing_input_get"),
                RoutingDir::Output => ("track routing output get", "track_routing_output_get"),
            };
            execute_command_resolved(
                runtime,
                cmd_name,
                json!({ "track_ref": null }),
                || Ok(json!({ "track_ref": build_track_ref(track)? })),
                |resolved| {
                    let mut client = runtime.client()?;
                    executed(call(
                        &mut client,
                        method,
                        json!({ "track_ref": resolved["track_ref"] }),
                    )?)
                },
            )
        }
        Track::RoutingSet {
            dir,
            routing_type,
            routing_channel,
            track,
        } => {
            let (cmd_name, method) = match dir {
                RoutingDir::Input => ("track routing input set", "track_routing_input_set"),
                RoutingDir::Output => ("track routing output set", "track_routing_output_set"),
            };
            execute_command_resolved(
                runtime,
                cmd_name,
                json!({
                    "track_ref": null,
                    "routing_type": routing_type,
                    "routing_channel": routing_channel,
                }),
                || {
                    Ok(json!({
                        "track_ref": build_track_ref(track)?,
                        "routing_type": routing_type,
                        "routing_channel": routing_channel,
                    }))
                },
                |resolved| {
                    let valid_type =
                        require_non_empty_string("type", routing_type, ROUTING_TYPE_HINT)?;
                    let valid_channel = match routing_channel {
                        None => None,
                        Some(ch) => Some(require_non_empty_string(
                            "channel",
                            ch,
                            ROUTING_CHANNEL_HINT,
                        )?),
                    };
                    let mut client = runtime.client()?;
                    executed(call(
                        &mut client,
                        method,
                        json!({
                            "track_ref": resolved["track_ref"],
                            "routing_type": valid_type,
                            "routing_channel": valid_channel,
                        }),
                    )?)
                },
            )
        }
        Track::MeterGet {
            track,
            samples,
            interval_ms,
        } => execute_command_resolved(
            runtime,
            "track meter get",
            json!({ "track_ref": null, "samples": samples, "interval_ms": interval_ms }),
            || {
                Ok(json!({
                    "track_ref": build_track_ref(track)?,
                    "samples": samples,
                    "interval_ms": interval_ms,
                }))
            },
            |resolved| {
                executed(sample_meter(*samples, *interval_ms, || {
                    let mut client = runtime.client()?;
                    call(
                        &mut client,
                        "track_meter_get",
                        json!({ "track_ref": resolved["track_ref"] }),
                    )
                })?)
            },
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
    fn parse_covers_track_commands_and_declines_send_oob_or_unknown() {
        assert!(matches!(
            parse(&words("info --track-index 0")),
            Some(Track::Info(_))
        ));
        assert!(matches!(
            parse(&words("panning set --track-index 0 -- -0.25")),
            Some(Track::FacetSet {
                kind: FacetKind::Panning,
                value: FacetValue::Float(v),
                ..
            }) if v == -0.25
        ));
        assert!(matches!(
            parse(&words("routing output set --type Master --channel 3/4 --track-name=Bass")),
            Some(Track::RoutingSet {
                dir: RoutingDir::Output,
                routing_type,
                routing_channel: Some(ch),
                ..
            }) if routing_type == "Master" && ch == "3/4"
        ));
        assert!(matches!(
            parse(&words(
                "meter get --track-index 0 --samples 20 --interval-ms 50"
            )),
            Some(Track::MeterGet {
                samples: 20,
                interval_ms: 50,
                ..
            })
        ));
        for line in [
            "",
            "info --help",
            "name get --track-index 0",
            "send get -- -1 --track-index 0",
            "send set 0 1.5 --track-index 0",
            "routing output set --track-index 0",
            "meter get --track-index 0 --unknown",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
