//! The `mixer` command group, as in `commands/mixer.py`.

use std::process::ExitCode;

use serde_json::{Value, json};

use crate::commands::Executed;
use crate::errors::Stop;
use crate::gui::live_ax;
use crate::mix_audit::{self, DEFAULT_TOLERANCE, UNITY_VOLUME};
use crate::pystr;
use crate::remote::{call, executed, parse_float_arg, parse_signed_float_arg};
use crate::runtime::{Runtime, execute_command};

pub enum Mixer {
    CrossfaderGet,
    CrossfaderSet(f64),
    CueVolumeGet,
    CueVolumeSet(f64),
    CueRoutingGet,
    CueRoutingSet(String),
    Audit { unity_volume: f64, tolerance: f64 },
}

fn split_option(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

fn parse_audit(args: &[String]) -> Option<Mixer> {
    let mut unity_volume = None;
    let mut tolerance = None;
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline) = split_option(token);
        match name {
            "--unity-volume" => {
                if unity_volume.is_some() {
                    return None;
                }
                let raw = match inline {
                    Some(v) => v,
                    None => tokens.next()?.as_str(),
                };
                unity_volume = Some(parse_signed_float_arg(raw)?);
            }
            "--tolerance" => {
                if tolerance.is_some() {
                    return None;
                }
                let raw = match inline {
                    Some(v) => v,
                    None => tokens.next()?.as_str(),
                };
                tolerance = Some(parse_signed_float_arg(raw)?);
            }
            _ => return None,
        }
    }
    Some(Mixer::Audit {
        unity_volume: unity_volume.unwrap_or(UNITY_VOLUME),
        tolerance: tolerance.unwrap_or(DEFAULT_TOLERANCE),
    })
}

pub fn parse(args: &[String]) -> Option<Mixer> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["audit", ..] => parse_audit(&args[1..]),
        ["crossfader", "get"] => Some(Mixer::CrossfaderGet),
        ["crossfader", "set", value] => parse_float_arg(value).map(Mixer::CrossfaderSet),
        ["crossfader", "set", "--", value] => {
            parse_signed_float_arg(value).map(Mixer::CrossfaderSet)
        }
        ["cue-volume", "get"] => Some(Mixer::CueVolumeGet),
        ["cue-volume", "set", value] => parse_float_arg(value).map(Mixer::CueVolumeSet),
        ["cue-volume", "set", "--", value] => {
            parse_signed_float_arg(value).map(Mixer::CueVolumeSet)
        }
        ["cue-routing", "get"] => Some(Mixer::CueRoutingGet),
        // A blank routing is rejected before the envelope exists in the original: leave it there.
        ["cue-routing", "set", routing] if !routing.starts_with('-') => {
            let stripped = pystr::strip(routing);
            (!stripped.is_empty()).then(|| Mixer::CueRoutingSet(stripped.to_string()))
        }
        _ => None,
    }
}

impl Mixer {
    fn name(&self) -> &'static str {
        match self {
            Self::CrossfaderGet => "mixer crossfader get",
            Self::CrossfaderSet(_) => "mixer crossfader set",
            Self::CueVolumeGet => "mixer cue-volume get",
            Self::CueVolumeSet(_) => "mixer cue-volume set",
            Self::CueRoutingGet => "mixer cue-routing get",
            Self::CueRoutingSet(_) => "mixer cue-routing set",
            Self::Audit { .. } => "mixer audit",
        }
    }

    fn remote(&self) -> &'static str {
        match self {
            Self::CrossfaderGet => "mixer_crossfader_get",
            Self::CrossfaderSet(_) => "mixer_crossfader_set",
            Self::CueVolumeGet => "mixer_cue_volume_get",
            Self::CueVolumeSet(_) => "mixer_cue_volume_set",
            Self::CueRoutingGet => "mixer_cue_routing_get",
            Self::CueRoutingSet(_) => "mixer_cue_routing_set",
            Self::Audit { .. } => "mixer_audit",
        }
    }

    fn args(&self) -> Value {
        match self {
            Self::CrossfaderSet(value) | Self::CueVolumeSet(value) => json!({ "value": value }),
            Self::CueRoutingSet(routing) => json!({ "routing": routing }),
            Self::Audit {
                unity_volume,
                tolerance,
            } => json!({ "unity_volume": unity_volume, "tolerance": tolerance }),
            _ => json!({}),
        }
    }
}

pub fn execute(command: &Mixer, runtime: &Runtime) -> Option<ExitCode> {
    execute_command(runtime, command.name(), command.args(), || match command {
        Mixer::Audit {
            unity_volume,
            tolerance,
        } => {
            mix_audit::validate_reference(*unity_volume, *tolerance)?;
            let mut client = runtime.client()?;
            let payload = call(&mut client, "mixer_audit", json!({}))?;
            let audited = mix_audit::audit_mix(&payload, *unity_volume, *tolerance)?;
            let human = mix_audit::format_mix_audit(&audited);
            Ok(Executed {
                result: audited,
                human: Some(human),
            })
        }
        _ => {
            let mut client = runtime.client()?;
            match call(&mut client, command.remote(), command.args()) {
                // Live 12.4 has no song.cue_routing: use the Cue Out chooser in Live's window.
                Err(Stop::Error(error))
                    if live_ax::gui_fallback_allowed(&error, runtime.headless) =>
                {
                    executed(match command {
                        Mixer::CueRoutingGet => live_ax::cue_routing_get(&mut client)?,
                        Mixer::CueRoutingSet(routing) => {
                            live_ax::cue_routing_set(&mut client, routing)?
                        }
                        _ => return Err(Stop::Error(error)),
                    })
                }
                result => executed(result?),
            }
        }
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
        assert!(matches!(
            parse(&words("audit")),
            Some(Mixer::Audit { unity_volume, tolerance })
                if (unity_volume - UNITY_VOLUME).abs() < 1e-12
                    && (tolerance - DEFAULT_TOLERANCE).abs() < 1e-12
        ));
        assert!(matches!(
            parse(&words("audit --unity-volume 0.9 --tolerance=0.05")),
            Some(Mixer::Audit { unity_volume, tolerance })
                if (unity_volume - 0.9).abs() < 1e-12 && (tolerance - 0.05).abs() < 1e-12
        ));
        assert!(matches!(
            parse(&words("audit --unity-volume -0.1")),
            Some(Mixer::Audit { unity_volume, .. }) if (unity_volume + 0.1).abs() < 1e-12
        ));
        assert!(matches!(
            parse(&words("crossfader set 0.5")),
            Some(Mixer::CrossfaderSet(v)) if v == 0.5
        ));
        assert!(matches!(
            parse(&words("crossfader set -- -0.5")),
            Some(Mixer::CrossfaderSet(v)) if v == -0.5
        ));
        assert!(matches!(
            parse(&words("cue-routing set Master")),
            Some(Mixer::CueRoutingSet(r)) if r == "Master"
        ));
        for line in [
            "",
            "audit --help",
            "audit extra",
            "audit --unity-volume",
            "audit --unity-volume abc",
            "audit --unity-volume 0.8 --unity-volume 0.9",
            "crossfader set -0.5",
            "crossfader set",
            "cue-volume set 1e3",
            "cue-routing set -x",
            "cue-routing get now",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
        let blank = vec![
            "cue-routing".to_string(),
            "set".to_string(),
            " ".to_string(),
        ];
        assert!(parse(&blank).is_none());
    }
}
