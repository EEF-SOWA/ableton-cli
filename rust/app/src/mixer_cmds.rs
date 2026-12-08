//! The `mixer` command group, as in `commands/mixer.py` (`mixer audit` stays with the original:
//! its `mix_audit` analysis is not ported).

use std::process::ExitCode;

use serde_json::{Value, json};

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
}

pub fn parse(args: &[String]) -> Option<Mixer> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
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
        }
    }

    fn args(&self) -> Value {
        match self {
            Self::CrossfaderSet(value) | Self::CueVolumeSet(value) => json!({ "value": value }),
            Self::CueRoutingSet(routing) => json!({ "routing": routing }),
            _ => json!({}),
        }
    }
}

pub fn execute(command: &Mixer, runtime: &Runtime) -> Option<ExitCode> {
    execute_command(runtime, command.name(), command.args(), || {
        let mut client = runtime.client()?;
        executed(call(&mut client, command.remote(), command.args())?)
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
            "audit",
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
