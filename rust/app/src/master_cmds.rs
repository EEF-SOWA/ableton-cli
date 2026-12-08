//! The `master` command group, as in `commands/master.py` and `_meter_commands.py`.

use std::process::ExitCode;

use serde_json::{Value, json};

use crate::client::AbletonClient;
use crate::refs::{
    DeviceRefOpts, ParameterRefOpts, RefParseSpec, build_device_ref, build_parameter_ref,
    parse_ref_args,
};
use crate::remote::{
    call, executed, parse_float_arg, parse_meter_options, parse_signed_float_arg, sample_meter,
};
use crate::runtime::{Runtime, execute_command, execute_command_resolved};

const EFFECT_TYPES: [&str; 4] = ["eq8", "limiter", "compressor", "utility"];

pub enum Master {
    Info,
    VolumeGet,
    VolumeSet(f64),
    PanningGet,
    PanningSet(f64),
    DevicesList,
    EffectKeys(&'static str),
    EffectSet {
        kind: &'static str,
        value: f64,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
    EffectObserve {
        kind: &'static str,
        device: DeviceRefOpts,
    },
    MeterGet {
        samples: i64,
        interval_ms: i64,
    },
}

fn find_effect_type(kind: &str) -> Option<&'static str> {
    EFFECT_TYPES.iter().find(|known| **known == kind).copied()
}

pub fn parse(args: &[String]) -> Option<Master> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["info"] => Some(Master::Info),
        ["volume", "get"] => Some(Master::VolumeGet),
        ["volume", "set", value] => parse_float_arg(value).map(Master::VolumeSet),
        ["volume", "set", "--", value] => parse_signed_float_arg(value).map(Master::VolumeSet),
        ["panning", "get"] => Some(Master::PanningGet),
        ["panning", "set", value] => parse_float_arg(value).map(Master::PanningSet),
        ["panning", "set", "--", value] => parse_signed_float_arg(value).map(Master::PanningSet),
        ["devices", "list"] => Some(Master::DevicesList),
        ["effect", kind, "keys"] => find_effect_type(kind).map(Master::EffectKeys),
        ["effect", kind, "set", ..] => {
            let kind = find_effect_type(kind)?;
            let parsed = parse_ref_args(
                &args[3..],
                RefParseSpec {
                    allow_track: false,
                    allow_device: true,
                    allow_selected_device: false,
                    allow_parameter_full: true,
                    allow_parameter_key: true,
                    expected_positionals: 1,
                },
            )?;
            let value = parse_signed_float_arg(&parsed.positionals[0])?;
            Some(Master::EffectSet {
                kind,
                value,
                device: parsed.device,
                parameter: parsed.parameter,
            })
        }
        ["effect", kind, "observe", ..] => {
            let kind = find_effect_type(kind)?;
            let parsed = parse_ref_args(
                &args[3..],
                RefParseSpec {
                    allow_track: false,
                    allow_device: true,
                    allow_selected_device: false,
                    allow_parameter_full: false,
                    allow_parameter_key: false,
                    expected_positionals: 0,
                },
            )?;
            Some(Master::EffectObserve {
                kind,
                device: parsed.device,
            })
        }
        ["meter", "get", ..] => {
            let (samples, interval_ms) = parse_meter_options(&args[2..])?;
            Some(Master::MeterGet {
                samples,
                interval_ms,
            })
        }
        _ => None,
    }
}

impl Master {
    fn name(&self) -> String {
        match self {
            Self::Info => "master info".into(),
            Self::VolumeGet => "master volume get".into(),
            Self::VolumeSet(_) => "master volume set".into(),
            Self::PanningGet => "master panning get".into(),
            Self::PanningSet(_) => "master panning set".into(),
            Self::DevicesList => "master devices list".into(),
            Self::EffectKeys(kind) => format!("master effect {kind} keys"),
            Self::EffectSet { kind, .. } => format!("master effect {kind} set"),
            Self::EffectObserve { kind, .. } => format!("master effect {kind} observe"),
            Self::MeterGet { .. } => "master meter get".into(),
        }
    }

    fn args(&self) -> Value {
        match self {
            Self::VolumeSet(value) | Self::PanningSet(value) => json!({ "value": value }),
            Self::EffectKeys(kind) => json!({ "effect_type": kind }),
            Self::MeterGet {
                samples,
                interval_ms,
            } => json!({ "samples": samples, "interval_ms": interval_ms }),
            _ => json!({}),
        }
    }

    fn remote(&self) -> &'static str {
        match self {
            Self::Info => "master_info",
            Self::VolumeGet => "master_volume_get",
            Self::VolumeSet(_) => "master_volume_set",
            Self::PanningGet => "master_panning_get",
            Self::PanningSet(_) => "master_panning_set",
            Self::DevicesList => "master_devices_list",
            Self::EffectKeys(_) => "master_effect_keys",
            Self::EffectSet { .. } => "master_effect_set",
            Self::EffectObserve { .. } => "master_effect_observe",
            Self::MeterGet { .. } => "master_meter_get",
        }
    }
}

pub fn execute(command: &Master, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        Master::EffectSet {
            kind,
            value,
            device,
            parameter,
        } => {
            let cmd_name = command.name();
            let raw_args = json!({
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
                        "device_ref": build_device_ref(device)?,
                        "parameter_ref": build_parameter_ref(parameter)?,
                        "value": value,
                    }))
                },
                |resolved| {
                    let mut client = runtime.client()?;
                    let payload = json!({
                        "effect_type": kind,
                        "device_ref": resolved["device_ref"],
                        "parameter_ref": resolved["parameter_ref"],
                        "value": value,
                    });
                    executed(call(&mut client, "master_effect_set", payload)?)
                },
            )
        }
        Master::EffectObserve { kind, device } => {
            let cmd_name = command.name();
            let raw_args = json!({ "device_ref": null });
            execute_command_resolved(
                runtime,
                &cmd_name,
                raw_args,
                || {
                    Ok(json!({
                        "device_ref": build_device_ref(device)?,
                    }))
                },
                |resolved| {
                    let mut client = runtime.client()?;
                    let payload = json!({
                        "effect_type": kind,
                        "device_ref": resolved["device_ref"],
                    });
                    executed(call(&mut client, "master_effect_observe", payload)?)
                },
            )
        }
        Master::MeterGet {
            samples,
            interval_ms,
        } => execute_command(runtime, &command.name(), command.args(), || {
            let mut client_opt: Option<AbletonClient> = None;
            let result = sample_meter(*samples, *interval_ms, || {
                if client_opt.is_none() {
                    client_opt = Some(runtime.client()?);
                }
                let client = client_opt.as_mut().expect("client initialized");
                call(client, "master_meter_get", json!({}))
            })?;
            executed(result)
        }),
        _ => execute_command(runtime, &command.name(), command.args(), || {
            let mut client = runtime.client()?;
            let args = match command {
                Master::EffectKeys(_) | Master::VolumeSet(_) | Master::PanningSet(_) => {
                    command.args()
                }
                _ => json!({}),
            };
            executed(call(&mut client, command.remote(), args)?)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_the_group_and_declines_the_rest() {
        assert!(matches!(parse(&words("info")), Some(Master::Info)));
        assert!(matches!(
            parse(&words("panning set -- 0.0")),
            Some(Master::PanningSet(v)) if v == 0.0
        ));
        assert!(matches!(
            parse(&words("panning set -- -0.25")),
            Some(Master::PanningSet(v)) if v == -0.25
        ));
        assert!(matches!(
            parse(&words("effect eq8 keys")),
            Some(Master::EffectKeys("eq8"))
        ));
        assert!(matches!(
            parse(&words(
                "effect limiter set 0.4 --device-query Limiter --parameter-key ceiling"
            )),
            Some(Master::EffectSet {
                kind: "limiter",
                ..
            })
        ));
        assert!(matches!(
            parse(&words("effect eq8 observe --device-index 0")),
            Some(Master::EffectObserve { kind: "eq8", .. })
        ));
        assert!(matches!(
            parse(&words("meter get --samples 3 --interval-ms=0")),
            Some(Master::MeterGet {
                samples: 3,
                interval_ms: 0
            })
        ));
        assert!(matches!(
            parse(&words("meter get")),
            Some(Master::MeterGet {
                samples: 1,
                interval_ms: 50
            })
        ));
        for line in [
            "",
            "volume set",
            "volume set -1",
            "effect eq8 set --selected-device 0.5",
            "effect eq8 observe --selected-device",
            "effect reverb keys",
            "meter get --samples",
            "meter get --samples x",
            "meter get extra",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
