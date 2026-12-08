//! The `effect` and `synth` command groups, as in `commands/{effect,synth,_device_family}.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::AppError;
use crate::refs::{
    DeviceRefOpts, ParameterRefOpts, RefParseSpec, TrackRefOpts, build_device_ref,
    build_parameter_ref, build_track_ref, parse_ref_args,
};
use crate::remote::{
    call, executed, parse_int_arg, parse_signed_float_arg, parse_value_options,
    require_non_empty_string, require_non_negative,
};
use crate::runtime::{Runtime, execute_command, execute_command_resolved};

const TRACK_INDEX_HINT: &str = "Use a valid track index from 'ableton-cli tracks list'.";

const EFFECT_TYPES: [(&str, &str); 9] = [
    ("eq8", "eq8"),
    ("limiter", "limiter"),
    ("compressor", "compressor"),
    ("auto_filter", "auto-filter"),
    ("reverb", "reverb"),
    ("utility", "utility"),
    ("roar", "roar"),
    ("hybrid_reverb", "hybrid-reverb"),
    ("shifter", "shifter"),
];

const SYNTH_TYPES: [(&str, &str); 3] = [
    ("wavetable", "wavetable"),
    ("drift", "drift"),
    ("meld", "meld"),
];

#[derive(Clone, Copy)]
pub enum Family {
    Effect,
    Synth,
}

impl Family {
    fn name(self) -> &'static str {
        match self {
            Self::Effect => "effect",
            Self::Synth => "synth",
        }
    }

    fn type_arg(self) -> &'static str {
        match self {
            Self::Effect => "effect_type",
            Self::Synth => "synth_type",
        }
    }

    fn standard_types(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Effect => &EFFECT_TYPES,
            Self::Synth => &SYNTH_TYPES,
        }
    }
}

pub enum DeviceFamilyCommand {
    Find {
        family: Family,
        track: Option<i64>,
        device_type: Option<String>,
    },
    ParametersList {
        family: Family,
        track: TrackRefOpts,
        device: DeviceRefOpts,
    },
    Observe {
        family: Family,
        track: TrackRefOpts,
        device: DeviceRefOpts,
    },
    ParameterSet {
        family: Family,
        value: f64,
        track: TrackRefOpts,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
    StandardKeys {
        family: Family,
        device_type: &'static str,
        cli_name: &'static str,
    },
    StandardObserve {
        family: Family,
        device_type: &'static str,
        cli_name: &'static str,
        track: TrackRefOpts,
        device: DeviceRefOpts,
    },
    StandardSet {
        family: Family,
        device_type: &'static str,
        cli_name: &'static str,
        value: f64,
        track: TrackRefOpts,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
}

fn parse_find(family: Family, args: &[String]) -> Option<DeviceFamilyCommand> {
    let mut values = parse_value_options(args, &["--track", "--type"])?;
    let device_type = values.pop()?;
    let track_raw = values.pop()?;
    let track = match track_raw {
        Some(ref text) => Some(parse_int_arg(text, true)?),
        None => None,
    };
    Some(DeviceFamilyCommand::Find {
        family,
        track,
        device_type,
    })
}

pub fn parse(family: Family, args: &[String]) -> Option<DeviceFamilyCommand> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["find", ..] => parse_find(family, &args[1..]),
        ["parameters", "list", ..] => {
            let parsed = parse_ref_args(
                &args[2..],
                RefParseSpec {
                    allow_track: true,
                    allow_device: true,
                    allow_selected_device: true,
                    allow_parameter_full: false,
                    allow_parameter_key: false,
                    expected_positionals: 0,
                },
            )?;
            Some(DeviceFamilyCommand::ParametersList {
                family,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["observe", ..] => {
            let parsed = parse_ref_args(
                &args[1..],
                RefParseSpec {
                    allow_track: true,
                    allow_device: true,
                    allow_selected_device: true,
                    allow_parameter_full: false,
                    allow_parameter_key: false,
                    expected_positionals: 0,
                },
            )?;
            Some(DeviceFamilyCommand::Observe {
                family,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["parameter", "set", ..] => {
            let parsed = parse_ref_args(
                &args[2..],
                RefParseSpec {
                    allow_track: true,
                    allow_device: true,
                    allow_selected_device: true,
                    allow_parameter_full: true,
                    allow_parameter_key: true,
                    expected_positionals: 1,
                },
            )?;
            let value = parse_signed_float_arg(&parsed.positionals[0])?;
            Some(DeviceFamilyCommand::ParameterSet {
                family,
                value,
                track: parsed.track,
                device: parsed.device,
                parameter: parsed.parameter,
            })
        }
        [sub, action, ..] => {
            let &(device_type, cli_name) = family
                .standard_types()
                .iter()
                .find(|(_, cli)| *cli == sub)?;
            match action {
                "keys" if args.len() == 2 => Some(DeviceFamilyCommand::StandardKeys {
                    family,
                    device_type,
                    cli_name,
                }),
                "observe" => {
                    let parsed = parse_ref_args(
                        &args[2..],
                        RefParseSpec {
                            allow_track: true,
                            allow_device: true,
                            allow_selected_device: true,
                            allow_parameter_full: false,
                            allow_parameter_key: false,
                            expected_positionals: 0,
                        },
                    )?;
                    Some(DeviceFamilyCommand::StandardObserve {
                        family,
                        device_type,
                        cli_name,
                        track: parsed.track,
                        device: parsed.device,
                    })
                }
                "set" => {
                    let parsed = parse_ref_args(
                        &args[2..],
                        RefParseSpec {
                            allow_track: true,
                            allow_device: true,
                            allow_selected_device: true,
                            allow_parameter_full: false,
                            allow_parameter_key: true,
                            expected_positionals: 1,
                        },
                    )?;
                    let value = parse_signed_float_arg(&parsed.positionals[0])?;
                    Some(DeviceFamilyCommand::StandardSet {
                        family,
                        device_type,
                        cli_name,
                        value,
                        track: parsed.track,
                        device: parsed.device,
                        parameter: parsed.parameter,
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

pub fn execute(command: &DeviceFamilyCommand, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        DeviceFamilyCommand::Find {
            family,
            track,
            device_type,
        } => {
            let fam_name = family.name();
            let type_arg = family.type_arg();
            let cmd_name = format!("{fam_name} find");
            let mut raw_args = Map::new();
            raw_args.insert("track".into(), json!(track));
            raw_args.insert(type_arg.into(), json!(device_type));

            execute_command(runtime, &cmd_name, Value::Object(raw_args), || {
                let valid_track = track
                    .map(|t| require_non_negative("track", t, TRACK_INDEX_HINT))
                    .transpose()?;
                let valid_type = match device_type {
                    Some(raw) => {
                        let parsed = require_non_empty_string(
                            type_arg,
                            raw,
                            &format!("Pass a non-empty {fam_name} type."),
                        )?;
                        let normalized = parsed.to_ascii_lowercase();
                        let type_names: Vec<&str> =
                            family.standard_types().iter().map(|(dt, _)| *dt).collect();
                        if !type_names.contains(&normalized.as_str()) {
                            return Err(AppError::invalid_argument(
                                format!("{type_arg} must be one of {}", type_names.join(", ")),
                                &format!("Use a supported {fam_name} type."),
                            )
                            .into());
                        }
                        Some(normalized)
                    }
                    None => None,
                };
                let mut payload = Map::new();
                if let Some(t) = valid_track {
                    payload.insert("track".into(), json!(t));
                }
                if let Some(dt) = valid_type {
                    payload.insert(type_arg.into(), json!(dt));
                }
                let mut client = runtime.client()?;
                let remote = format!("find_{fam_name}_devices");
                executed(call(&mut client, &remote, Value::Object(payload))?)
            })
        }
        DeviceFamilyCommand::ParametersList {
            family,
            track,
            device,
        } => {
            let fam_name = family.name();
            let cmd_name = format!("{fam_name} parameters list");
            let remote = format!("list_{fam_name}_parameters");
            run_track_device(runtime, &cmd_name, &remote, track, device, None)
        }
        DeviceFamilyCommand::Observe {
            family,
            track,
            device,
        } => {
            let fam_name = family.name();
            let cmd_name = format!("{fam_name} observe");
            let remote = format!("observe_{fam_name}_parameters");
            run_track_device(runtime, &cmd_name, &remote, track, device, None)
        }
        DeviceFamilyCommand::ParameterSet {
            family,
            value,
            track,
            device,
            parameter,
        } => {
            let fam_name = family.name();
            let cmd_name = format!("{fam_name} parameter set");
            let remote = format!("set_{fam_name}_parameter_safe");
            let raw_args = json!({
                "track_ref": null,
                "device_ref": null,
                "parameter_ref": null,
                "value": value,
            });
            execute_command_resolved(
                runtime,
                &cmd_name,
                raw_args,
                || {
                    Ok(json!({
                        "track_ref": build_track_ref(track)?,
                        "device_ref": build_device_ref(device)?,
                        "parameter_ref": build_parameter_ref(parameter)?,
                        "value": value,
                    }))
                },
                |resolved| {
                    let mut client = runtime.client()?;
                    let payload = json!({
                        "track_ref": resolved["track_ref"],
                        "device_ref": resolved["device_ref"],
                        "parameter_ref": resolved["parameter_ref"],
                        "value": value,
                    });
                    executed(call(&mut client, &remote, payload)?)
                },
            )
        }
        DeviceFamilyCommand::StandardKeys {
            family,
            device_type,
            cli_name,
        } => {
            let fam_name = family.name();
            let type_arg = family.type_arg();
            let cmd_name = format!("{fam_name} {cli_name} keys");
            let remote = format!("list_standard_{fam_name}_keys");
            execute_command(runtime, &cmd_name, json!({}), || {
                let mut payload = Map::new();
                payload.insert(type_arg.into(), json!(device_type));
                let mut client = runtime.client()?;
                executed(call(&mut client, &remote, Value::Object(payload))?)
            })
        }
        DeviceFamilyCommand::StandardObserve {
            family,
            device_type,
            cli_name,
            track,
            device,
        } => {
            let fam_name = family.name();
            let cmd_name = format!("{fam_name} {cli_name} observe");
            let remote = format!("observe_standard_{fam_name}_state");
            run_track_device(
                runtime,
                &cmd_name,
                &remote,
                track,
                device,
                Some((family.type_arg(), device_type)),
            )
        }
        DeviceFamilyCommand::StandardSet {
            family,
            device_type,
            cli_name,
            value,
            track,
            device,
            parameter,
        } => {
            let fam_name = family.name();
            let type_arg = family.type_arg();
            let cmd_name = format!("{fam_name} {cli_name} set");
            let remote = format!("set_standard_{fam_name}_parameter_safe");
            let raw_args = json!({
                "track_ref": null,
                "device_ref": null,
                "parameter_ref": null,
                "value": value,
            });
            execute_command_resolved(
                runtime,
                &cmd_name,
                raw_args,
                || {
                    Ok(json!({
                        "track_ref": build_track_ref(track)?,
                        "device_ref": build_device_ref(device)?,
                        "parameter_ref": build_parameter_ref(parameter)?,
                        "value": value,
                    }))
                },
                |resolved| {
                    let mut client = runtime.client()?;
                    let mut payload = Map::new();
                    payload.insert(type_arg.into(), json!(device_type));
                    payload.insert("track_ref".into(), resolved["track_ref"].clone());
                    payload.insert("device_ref".into(), resolved["device_ref"].clone());
                    payload.insert("parameter_ref".into(), resolved["parameter_ref"].clone());
                    payload.insert("key".into(), resolved["parameter_ref"]["key"].clone());
                    payload.insert("value".into(), json!(value));
                    executed(call(&mut client, &remote, Value::Object(payload))?)
                },
            )
        }
    }
}

fn run_track_device(
    runtime: &Runtime,
    command_name: &str,
    remote_command: &str,
    track: &TrackRefOpts,
    device: &DeviceRefOpts,
    extra_type: Option<(&'static str, &'static str)>,
) -> Option<ExitCode> {
    let raw_args = json!({
        "track_ref": null,
        "device_ref": null,
    });
    execute_command_resolved(
        runtime,
        command_name,
        raw_args,
        || {
            Ok(json!({
                "track_ref": build_track_ref(track)?,
                "device_ref": build_device_ref(device)?,
            }))
        },
        |resolved| {
            let mut client = runtime.client()?;
            let mut payload = Map::new();
            if let Some((k, v)) = extra_type {
                payload.insert(k.into(), json!(v));
            }
            payload.insert("track_ref".into(), resolved["track_ref"].clone());
            payload.insert("device_ref".into(), resolved["device_ref"].clone());
            executed(call(&mut client, remote_command, Value::Object(payload))?)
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
    fn parse_covers_effect_and_synth_and_declines_invalid_forms() {
        assert!(matches!(
            parse(Family::Effect, &words("find --track 0 --type eq8")),
            Some(DeviceFamilyCommand::Find { track: Some(0), .. })
        ));
        assert!(matches!(
            parse(
                Family::Effect,
                &words("parameter set --track-index 0 --device-index 0 --parameter-index 7 -- -2.0")
            ),
            Some(DeviceFamilyCommand::ParameterSet { value, .. }) if value == -2.0
        ));
        assert!(matches!(
            parse(
                Family::Synth,
                &words(
                    "wavetable set 0.6 --selected-track --selected-device --parameter-key filter_cutoff"
                )
            ),
            Some(DeviceFamilyCommand::StandardSet {
                device_type: "wavetable",
                ..
            })
        ));
        assert!(matches!(
            parse(
                Family::Effect,
                &words("auto-filter observe --track-index 0 --device-index 0")
            ),
            Some(DeviceFamilyCommand::StandardObserve {
                device_type: "auto_filter",
                ..
            })
        ));
        // Old positional invocation or unsupported selector must fall back to Click usage error
        for (fam, line) in [
            (Family::Effect, "compressor set 0 0 ratio 0.5"),
            (Family::Effect, "compressor observe 0 0"),
            (
                Family::Effect,
                "eq8 set 0.5 --track-index 0 --device-index 0 --parameter-index 0",
            ),
            (Family::Synth, "unknown keys"),
            (Family::Effect, "find --track abc"),
        ] {
            assert!(parse(fam, &words(line)).is_none(), "{line}");
        }
    }
}
