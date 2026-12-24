//! The `return-tracks` and `return-track` command groups, as in `commands/return_tracks.py`,
//! `commands/return_track.py`, and `_meter_commands.py`.

use std::process::ExitCode;

use serde_json::{Value, json};

use crate::client::AbletonClient;
use crate::errors::AppError;
use crate::pystr::{self, IntParse, format_py_float};
use crate::remote::{
    call, executed, parse_bool_arg, parse_float_arg, parse_int_arg, parse_text_arg,
    require_non_negative, sample_meter,
};
use crate::runtime::{Runtime, execute_command};

const RETURN_TRACK_INDEX_HINT: &str = "Use a valid return track index from 'return-tracks list'.";
const VOLUME_VALUE_HINT: &str = "Use a normalized volume value such as 0.75.";

fn index(text: &str) -> Option<i64> {
    parse_int_arg(text, false)
}

// ---- return-tracks ----

pub enum ReturnTracks {
    List,
    Create,
    Rename { return_track: i64, name: String },
    Delete(i64),
}

pub fn parse_tracks(args: &[String]) -> Option<ReturnTracks> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["list"] => Some(ReturnTracks::List),
        ["create"] => Some(ReturnTracks::Create),
        ["rename", track, name] => Some(ReturnTracks::Rename {
            return_track: index(track)?,
            name: parse_text_arg(name)?,
        }),
        ["delete", track] => index(track).map(ReturnTracks::Delete),
        _ => None,
    }
}

pub fn execute_tracks(command: &ReturnTracks, runtime: &Runtime) -> Option<ExitCode> {
    let (name, args) = match command {
        ReturnTracks::List => ("return-tracks list", json!({})),
        ReturnTracks::Create => ("return-tracks create", json!({})),
        ReturnTracks::Rename { return_track, name } => (
            "return-tracks rename",
            json!({ "return_track": return_track, "name": name }),
        ),
        ReturnTracks::Delete(track) => ("return-tracks delete", json!({ "return_track": track })),
    };
    let remote = match command {
        ReturnTracks::List => "return_tracks_list",
        ReturnTracks::Create => "return_track_create",
        ReturnTracks::Rename { .. } => "return_track_rename",
        ReturnTracks::Delete(_) => "return_track_delete",
    };
    // No validation here: the original passes the raw arguments to the client.
    execute_command(runtime, name, args.clone(), || {
        let mut client = runtime.client()?;
        executed(call(&mut client, remote, args)?)
    })
}

// ---- return-track ----

pub enum ReturnTrack {
    VolumeGet(i64),
    VolumeSet(i64, f64),
    MuteGet(i64),
    MuteSet(i64, bool),
    SoloGet(i64),
    SoloSet(i64, bool),
    MeterGet {
        return_track: i64,
        samples: i64,
        interval_ms: i64,
    },
}

fn parse_return_meter(args: &[String]) -> Option<ReturnTrack> {
    let mut track: Option<i64> = None;
    let mut samples: Option<i64> = None;
    let mut interval_ms: Option<i64> = None;
    let mut after_double_dash = false;
    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        if after_double_dash || !token.starts_with('-') {
            if track.is_some() {
                return None;
            }
            track = Some(parse_int_arg(token, after_double_dash)?);
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        let (name, inline) = match token.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (token.as_str(), None),
        };
        if !matches!(name, "--samples" | "--interval-ms") {
            return None;
        }
        let value = match inline {
            Some(v) => v,
            None => iter.next()?.as_str(),
        };
        let IntParse::Value(number) = pystr::parse_int(value) else {
            return None;
        };
        if name == "--samples" {
            samples = Some(number);
        } else {
            interval_ms = Some(number);
        }
    }
    Some(ReturnTrack::MeterGet {
        return_track: track?,
        samples: samples.unwrap_or(1),
        interval_ms: interval_ms.unwrap_or(50),
    })
}

pub fn parse_track(args: &[String]) -> Option<ReturnTrack> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["volume", "get", track] => index(track).map(ReturnTrack::VolumeGet),
        ["volume", "set", track, value] => Some(ReturnTrack::VolumeSet(
            index(track)?,
            parse_float_arg(value)?,
        )),
        ["mute", "get", track] => index(track).map(ReturnTrack::MuteGet),
        ["mute", "set", track, value] => {
            Some(ReturnTrack::MuteSet(index(track)?, parse_bool_arg(value)?))
        }
        ["solo", "get", track] => index(track).map(ReturnTrack::SoloGet),
        ["solo", "set", track, value] => {
            Some(ReturnTrack::SoloSet(index(track)?, parse_bool_arg(value)?))
        }
        ["meter", "get", ..] => parse_return_meter(&args[2..]),
        _ => None,
    }
}

impl ReturnTrack {
    fn name(&self) -> &'static str {
        match self {
            Self::VolumeGet(_) => "return-track volume get",
            Self::VolumeSet(..) => "return-track volume set",
            Self::MuteGet(_) => "return-track mute get",
            Self::MuteSet(..) => "return-track mute set",
            Self::SoloGet(_) => "return-track solo get",
            Self::SoloSet(..) => "return-track solo set",
            Self::MeterGet { .. } => "return-track meter get",
        }
    }

    fn track(&self) -> i64 {
        match self {
            Self::VolumeGet(t)
            | Self::VolumeSet(t, _)
            | Self::MuteGet(t)
            | Self::MuteSet(t, _)
            | Self::SoloGet(t)
            | Self::SoloSet(t, _)
            | Self::MeterGet {
                return_track: t, ..
            } => *t,
        }
    }

    fn args(&self) -> Value {
        let track = self.track();
        match self {
            Self::VolumeSet(_, value) => json!({ "return_track": track, "value": value }),
            Self::MuteSet(_, value) | Self::SoloSet(_, value) => {
                json!({ "return_track": track, "value": value })
            }
            Self::MeterGet {
                return_track,
                samples,
                interval_ms,
            } => json!({
                "return_track": return_track,
                "samples": samples,
                "interval_ms": interval_ms,
            }),
            _ => json!({ "return_track": track }),
        }
    }
}

pub fn execute_track(command: &ReturnTrack, runtime: &Runtime) -> Option<ExitCode> {
    if let ReturnTrack::MeterGet {
        return_track,
        samples,
        interval_ms,
    } = command
    {
        return execute_command(runtime, command.name(), command.args(), || {
            let mut client_opt: Option<AbletonClient> = None;
            let result = sample_meter(*samples, *interval_ms, || {
                let valid_track =
                    require_non_negative("return_track", *return_track, RETURN_TRACK_INDEX_HINT)?;
                if client_opt.is_none() {
                    client_opt = Some(runtime.client()?);
                }
                let client = client_opt.as_mut().expect("client initialized");
                call(
                    client,
                    "return_track_meter_get",
                    json!({ "return_track": valid_track }),
                )
            })?;
            executed(result)
        });
    }

    execute_command(runtime, command.name(), command.args(), || {
        // Validation runs before the client is built, as in the original.
        let track = require_non_negative("return_track", command.track(), RETURN_TRACK_INDEX_HINT)?;
        let (remote, args) = match command {
            ReturnTrack::VolumeGet(_) => {
                ("return_track_volume_get", json!({ "return_track": track }))
            }
            ReturnTrack::VolumeSet(_, value) => {
                if !(0.0..=1.0).contains(value) {
                    return Err(AppError::invalid_argument(
                        format!(
                            "value must be between 0.0 and 1.0, got {}",
                            format_py_float(*value)
                        ),
                        VOLUME_VALUE_HINT,
                    )
                    .into());
                }
                (
                    "return_track_volume_set",
                    json!({ "return_track": track, "value": value }),
                )
            }
            ReturnTrack::MuteGet(_) => ("return_track_mute_get", json!({ "return_track": track })),
            ReturnTrack::MuteSet(_, value) => (
                "return_track_mute_set",
                json!({ "return_track": track, "value": value }),
            ),
            ReturnTrack::SoloGet(_) => ("return_track_solo_get", json!({ "return_track": track })),
            ReturnTrack::SoloSet(_, value) => (
                "return_track_solo_set",
                json!({ "return_track": track, "value": value }),
            ),
            ReturnTrack::MeterGet { .. } => unreachable!(),
        };
        let mut client = runtime.client()?;
        executed(call(&mut client, remote, args)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_both_groups_and_declines_the_rest() {
        assert!(matches!(
            parse_tracks(&words("list")),
            Some(ReturnTracks::List)
        ));
        assert!(matches!(
            parse_tracks(&words("delete 2")),
            Some(ReturnTracks::Delete(2))
        ));
        assert!(matches!(
            parse_track(&words("volume set 1 0.5")),
            Some(ReturnTrack::VolumeSet(1, v)) if v == 0.5
        ));
        assert!(matches!(
            parse_track(&words("mute set 0 true")),
            Some(ReturnTrack::MuteSet(0, true))
        ));
        assert!(matches!(
            parse_track(&words("meter get 0 --samples 20 --interval-ms=50")),
            Some(ReturnTrack::MeterGet {
                return_track: 0,
                samples: 20,
                interval_ms: 50
            })
        ));
        for line in [
            "",
            "rename 1",
            "delete -1",
            "delete x",
            "create now",
            "rename 1 -x",
        ] {
            assert!(parse_tracks(&words(line)).is_none(), "{line}");
        }
        for line in [
            "",
            "meter get",
            "meter get -1",
            "meter get 0 1",
            "volume get",
            "volume get -1",
            "volume set 1 -0.5",
            "mute set 1 yes",
            "solo get 1 2",
        ] {
            assert!(parse_track(&words(line)).is_none(), "{line}");
        }
    }
}
