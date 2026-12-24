//! The `transport` command group, as in `commands/transport.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::commands::Executed;
use crate::errors::{AppError, ExitCode as AppExitCode, Stop};
use crate::output;
use crate::pystr;
use crate::pystr::format_py_float;
use crate::remote::{call, internal_error, parse_bool_arg, parse_float_arg, py_truthy};
use crate::runtime::{Runtime, execute_command};

const POSITION_TOLERANCE_BEATS: f64 = 1e-6;

pub enum Transport {
    Play,
    Stop,
    Toggle,
    Continue,
    TapTempo,
    Rewind,
    TempoGet,
    TempoSet(f64),
    MetronomeGet,
    MetronomeSet(bool),
    PositionGet,
    PositionSet(f64),
}

pub fn parse(args: &[String]) -> Option<Transport> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["play"] => Some(Transport::Play),
        ["stop"] => Some(Transport::Stop),
        ["toggle"] => Some(Transport::Toggle),
        ["continue"] => Some(Transport::Continue),
        ["tap-tempo"] => Some(Transport::TapTempo),
        ["rewind"] => Some(Transport::Rewind),
        ["tempo", "get"] => Some(Transport::TempoGet),
        ["tempo", "set", bpm] => parse_float_arg(bpm).map(Transport::TempoSet),
        ["metronome", "get"] => Some(Transport::MetronomeGet),
        ["metronome", "set", value] => parse_bool_arg(value).map(Transport::MetronomeSet),
        ["position", "get"] => Some(Transport::PositionGet),
        ["position", "set", beats] => parse_float_arg(beats).map(Transport::PositionSet),
        _ => None,
    }
}

impl Transport {
    fn name(&self) -> &'static str {
        match self {
            Self::Play => "transport play",
            Self::Stop => "transport stop",
            Self::Toggle => "transport toggle",
            Self::Continue => "transport continue",
            Self::TapTempo => "transport tap-tempo",
            Self::Rewind => "transport rewind",
            Self::TempoGet => "transport tempo get",
            Self::TempoSet(_) => "transport tempo set",
            Self::MetronomeGet => "transport metronome get",
            Self::MetronomeSet(_) => "transport metronome set",
            Self::PositionGet => "transport position get",
            Self::PositionSet(_) => "transport position set",
        }
    }

    fn args(&self) -> Value {
        match self {
            Self::TempoSet(bpm) => json!({ "bpm": bpm }),
            Self::MetronomeSet(enabled) => json!({ "enabled": enabled }),
            Self::PositionSet(beats) => json!({ "beats": beats }),
            _ => json!({}),
        }
    }
}

fn executed(result: Map<String, Value>) -> Result<Executed, Stop> {
    Ok(Executed {
        result,
        human: None,
    })
}

fn number(song: &Map<String, Value>, key: &str) -> Result<f64, Stop> {
    song.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(internal_error)
}

/// Live applies `current_song_time` writes after the handler returns, so the position is read
/// back in a separate request.
fn read_back_position(
    client: &mut AbletonClient,
    requested: f64,
) -> Result<Map<String, Value>, Stop> {
    let song = call(client, "song_info", json!({}))?;
    let actual = number(&song, "current_time")?;
    let playing = song.get("is_playing").ok_or_else(internal_error)?;
    let moved = if py_truthy(playing) {
        actual >= requested - POSITION_TOLERANCE_BEATS
    } else {
        (actual - requested).abs() <= POSITION_TOLERANCE_BEATS
    };
    if !moved {
        let details = output::object(json!({
            "mismatches": [{
                "attribute": "current_song_time",
                "requested": requested,
                "actual": actual,
            }]
        }));
        return Err(AppError::with_code(
            "INVALID_ARGUMENT",
            format!(
                "Live did not move the playhead to beat {}",
                format_py_float(requested)
            ),
            Some("Read the position with 'transport position get' and retry.".to_string()),
            AppExitCode::InvalidArgument,
            Some(details),
        )
        .into());
    }
    Ok(song)
}

fn verified_position(
    client: &mut AbletonClient,
    requested: f64,
) -> Result<Map<String, Value>, Stop> {
    let song = read_back_position(client, requested)?;
    let actual = number(&song, "current_time")?;
    Ok(output::object(
        json!({ "current_time": actual, "beat_position": actual }),
    ))
}

/// Starts playback so it begins at the stopped playhead: Live ignores a playhead moved while
/// stopped, but honours a write once playback runs.
fn start_from_playhead(
    client: &mut AbletonClient,
    remote_command: &str,
) -> Result<Map<String, Value>, Stop> {
    let before = call(client, "song_info", json!({}))?;
    let was_playing = py_truthy(before.get("is_playing").ok_or_else(internal_error)?);
    call(client, remote_command, json!({}))?;
    if was_playing {
        let after = call(client, "song_info", json!({}))?;
        let playing = py_truthy(after.get("is_playing").ok_or_else(internal_error)?);
        return Ok(output::object(json!({ "is_playing": playing })));
    }
    let playhead = number(&before, "current_time")?;
    call(
        client,
        "transport_position_set",
        json!({ "beats": playhead }),
    )?;
    let song = read_back_position(client, playhead)?;
    let playing = py_truthy(song.get("is_playing").ok_or_else(internal_error)?);
    Ok(output::object(json!({ "is_playing": playing })))
}

pub fn execute(command: &Transport, runtime: &Runtime) -> Option<ExitCode> {
    execute_command(runtime, command.name(), command.args(), || {
        let mut client = runtime.client()?;
        let client = &mut client;
        let result = match command {
            Transport::Play => start_from_playhead(client, "transport_play")?,
            Transport::Toggle => start_from_playhead(client, "transport_toggle")?,
            Transport::Stop => call(client, "transport_stop", json!({}))?,
            Transport::Continue => call(client, "transport_play", json!({}))?,
            Transport::TapTempo => call(client, "tap_tempo", json!({}))?,
            Transport::TempoGet => call(client, "transport_tempo_get", json!({}))?,
            Transport::TempoSet(bpm) => {
                if !(20.0..=999.0).contains(bpm) {
                    return Err(AppError::invalid_argument(
                        format!(
                            "bpm must be between 20.0 and 999.0, got {}",
                            format_py_float(*bpm)
                        ),
                        "Use a valid tempo value such as 120.",
                    )
                    .into());
                }
                call(client, "transport_tempo_set", json!({ "bpm": bpm }))?
            }
            Transport::MetronomeGet => call(client, "metronome_get", json!({}))?,
            Transport::MetronomeSet(enabled) => {
                call(client, "metronome_set", json!({ "enabled": enabled }))?
            }
            Transport::PositionGet => call(client, "transport_position_get", json!({}))?,
            Transport::PositionSet(beats) => {
                if *beats < 0.0 {
                    return Err(AppError::invalid_argument(
                        format!("beats must be >= 0, got {}", pystr::format_py_float(*beats)),
                        "Use a non-negative beat position such as 0 or 32.",
                    )
                    .into());
                }
                call(client, "transport_position_set", json!({ "beats": beats }))?;
                verified_position(client, *beats)?
            }
            Transport::Rewind => {
                call(client, "transport_rewind", json!({}))?;
                verified_position(client, 0.0)?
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
    fn parse_covers_the_group_and_declines_the_rest() {
        assert!(matches!(parse(&words("play")), Some(Transport::Play)));
        assert!(matches!(
            parse(&words("tempo set 128")),
            Some(Transport::TempoSet(bpm)) if bpm == 128.0
        ));
        assert!(matches!(
            parse(&words("metronome set true")),
            Some(Transport::MetronomeSet(true))
        ));
        for line in [
            "",
            "tempo",
            "tempo set",
            "tempo set -5",
            "tempo set abc",
            "metronome set yes",
            "play now",
            "héllo",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
