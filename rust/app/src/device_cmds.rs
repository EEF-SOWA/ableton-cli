//! The `device` command group, as in `src/ableton_cli/commands/device.py`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::device_profiles::{self, AliasEntry};
use crate::errors::{AppError, ExitCode as AppExitCode, Stop};
use crate::output;
use crate::pystr;
use crate::refs::{
    DeviceRefOpts, DeviceTrackRefOpts, ParameterRefOpts, build_device_ref, build_device_track_ref,
    build_parameter_ref,
};
use crate::remote::{
    call, executed, internal_error, parse_bool_arg, parse_int_arg, parse_signed_float_arg,
};
use crate::runtime::{Runtime, execute_command, execute_command_resolved};

const PARAMETER_ALIAS_PREFIX: &str = "alias:";

#[derive(Clone, Copy)]
pub enum TargetAction {
    ActiveGet,
    ChainsList,
    Delete,
    MacroList,
    ParametersList,
    PresetList,
    SidechainGet,
}

impl TargetAction {
    fn command_name(self) -> &'static str {
        match self {
            Self::ActiveGet => "device active get",
            Self::ChainsList => "device chains list",
            Self::Delete => "device delete",
            Self::MacroList => "device macro list",
            Self::ParametersList => "device parameters list",
            Self::PresetList => "device preset list",
            Self::SidechainGet => "device sidechain get",
        }
    }

    fn remote_command(self) -> &'static str {
        match self {
            Self::ActiveGet => "device_active_get",
            Self::ChainsList => "device_chains_list",
            Self::Delete => "device_delete",
            Self::MacroList => "device_macro_list",
            Self::ParametersList => "device_parameters_list",
            Self::PresetList => "device_preset_list",
            Self::SidechainGet => "device_sidechain_get",
        }
    }
}

pub enum Device {
    Target {
        action: TargetAction,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
    },
    ActiveSet {
        value: bool,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
    },
    MacroSet {
        macro_index: i64,
        value: f64,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
    },
    Move {
        to_index: i64,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
    },
    Insert {
        name: String,
        index: i64,
        track: DeviceTrackRefOpts,
    },
    PresetSet {
        preset_index: i64,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
    },
    SidechainSet {
        routing_type: String,
        routing_channel: Option<String>,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
    },
    ParameterSelect {
        item: String,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
    ParameterSet {
        value: f64,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
    ParameterSetDisplay {
        value: f64,
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
    Learn {
        track: DeviceTrackRefOpts,
        device: DeviceRefOpts,
        name: Option<String>,
        duration_ms: i64,
        interval_ms: i64,
        force: bool,
    },
}

#[derive(Clone, Copy, Default)]
struct DeviceParseSpec {
    allow_device: bool,
    allow_parameter: bool,
    allow_index: bool,
    allow_to_index: bool,
    allow_sidechain: bool,
    allow_learn: bool,
    expected_positionals: usize,
}

#[derive(Default)]
struct ParsedDeviceArgs {
    track: DeviceTrackRefOpts,
    device: DeviceRefOpts,
    parameter: ParameterRefOpts,
    index: Option<i64>,
    to_index: Option<i64>,
    routing_type: Option<String>,
    routing_channel: Option<String>,
    name: Option<String>,
    duration_ms: Option<i64>,
    interval_ms: Option<i64>,
    force: bool,
    positionals: Vec<String>,
}

fn take_opt_val<'a>(
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<&'a str> {
    match inline {
        Some(v) => Some(v),
        None => iter.next().map(String::as_str),
    }
}

fn apply_track_option<'a>(
    track: &mut DeviceTrackRefOpts,
    name: &str,
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<bool> {
    match name {
        "--track-index" => {
            if track.track.track_index.is_some() {
                return None;
            }
            track.track.track_index = Some(parse_int_arg(take_opt_val(inline, iter)?, true)?);
            Some(true)
        }
        "--track-name" => {
            if track.track.track_name.is_some() {
                return None;
            }
            track.track.track_name = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--selected-track" => {
            if inline.is_some() || track.track.selected_track {
                return None;
            }
            track.track.selected_track = true;
            Some(true)
        }
        "--track-query" => {
            if track.track.track_query.is_some() {
                return None;
            }
            track.track.track_query = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--track-ref" => {
            if track.track.track_ref.is_some() {
                return None;
            }
            track.track.track_ref = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--return-track-index" => {
            if track.return_track_index.is_some() {
                return None;
            }
            track.return_track_index = Some(parse_int_arg(take_opt_val(inline, iter)?, true)?);
            Some(true)
        }
        "--return-track-name" => {
            if track.return_track_name.is_some() {
                return None;
            }
            track.return_track_name = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--main" => {
            if inline.is_some() || track.main {
                return None;
            }
            track.main = true;
            Some(true)
        }
        _ => Some(false),
    }
}

fn apply_device_option<'a>(
    device: &mut DeviceRefOpts,
    name: &str,
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<bool> {
    match name {
        "--device-index" => {
            if device.device_index.is_some() {
                return None;
            }
            device.device_index = Some(parse_int_arg(take_opt_val(inline, iter)?, true)?);
            Some(true)
        }
        "--device-name" => {
            if device.device_name.is_some() {
                return None;
            }
            device.device_name = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--selected-device" => {
            if inline.is_some() || device.selected_device {
                return None;
            }
            device.selected_device = true;
            Some(true)
        }
        "--device-query" => {
            if device.device_query.is_some() {
                return None;
            }
            device.device_query = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--device-ref" => {
            if device.device_ref.is_some() {
                return None;
            }
            device.device_ref = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        _ => Some(false),
    }
}

fn apply_parameter_option<'a>(
    param: &mut ParameterRefOpts,
    name: &str,
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<bool> {
    match name {
        "--parameter-index" => {
            if param.parameter_index.is_some() {
                return None;
            }
            param.parameter_index = Some(parse_int_arg(take_opt_val(inline, iter)?, true)?);
            Some(true)
        }
        "--parameter-name" => {
            if param.parameter_name.is_some() {
                return None;
            }
            param.parameter_name = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--parameter-query" => {
            if param.parameter_query.is_some() {
                return None;
            }
            param.parameter_query = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--parameter-key" => {
            if param.parameter_key.is_some() {
                return None;
            }
            param.parameter_key = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        "--parameter-ref" => {
            if param.parameter_ref.is_some() {
                return None;
            }
            param.parameter_ref = Some(take_opt_val(inline, iter)?.to_string());
            Some(true)
        }
        _ => Some(false),
    }
}

fn parse_device_args(args: &[String], spec: DeviceParseSpec) -> Option<ParsedDeviceArgs> {
    let mut out = ParsedDeviceArgs::default();
    let mut iter = args.iter();
    let mut after_double_dash = false;

    while let Some(token) = iter.next() {
        if after_double_dash {
            out.positionals.push(token.clone());
            continue;
        }
        if token == "--" {
            after_double_dash = true;
            continue;
        }
        if !token.starts_with('-') || token == "-" {
            out.positionals.push(token.clone());
            continue;
        }

        let (name, inline) = match token.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v)),
            _ => (token.as_str(), None),
        };

        if apply_track_option(&mut out.track, name, inline, &mut iter)? {
            continue;
        }
        if spec.allow_device && apply_device_option(&mut out.device, name, inline, &mut iter)? {
            continue;
        }
        if spec.allow_parameter
            && apply_parameter_option(&mut out.parameter, name, inline, &mut iter)?
        {
            continue;
        }

        match name {
            "--index" if spec.allow_index => {
                if out.index.is_some() {
                    return None;
                }
                out.index = Some(parse_int_arg(take_opt_val(inline, &mut iter)?, true)?);
            }
            "--to-index" if spec.allow_to_index => {
                if out.to_index.is_some() {
                    return None;
                }
                out.to_index = Some(parse_int_arg(take_opt_val(inline, &mut iter)?, true)?);
            }
            "--type" if spec.allow_sidechain => {
                if out.routing_type.is_some() {
                    return None;
                }
                out.routing_type = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--channel" if spec.allow_sidechain => {
                if out.routing_channel.is_some() {
                    return None;
                }
                out.routing_channel = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--name" if spec.allow_learn => {
                if out.name.is_some() {
                    return None;
                }
                out.name = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--duration-ms" if spec.allow_learn => {
                if out.duration_ms.is_some() {
                    return None;
                }
                out.duration_ms = Some(parse_int_arg(take_opt_val(inline, &mut iter)?, true)?);
            }
            "--interval-ms" if spec.allow_learn => {
                if out.interval_ms.is_some() {
                    return None;
                }
                out.interval_ms = Some(parse_int_arg(take_opt_val(inline, &mut iter)?, true)?);
            }
            "--force" if spec.allow_learn => {
                if inline.is_some() || out.force {
                    return None;
                }
                out.force = true;
            }
            _ => return None,
        }
    }

    (out.positionals.len() == spec.expected_positionals).then_some(out)
}

fn target_spec(expected_positionals: usize) -> DeviceParseSpec {
    DeviceParseSpec {
        allow_device: true,
        expected_positionals,
        ..Default::default()
    }
}

fn param_spec() -> DeviceParseSpec {
    DeviceParseSpec {
        allow_device: true,
        allow_parameter: true,
        expected_positionals: 1,
        ..Default::default()
    }
}

pub fn parse(args: &[String]) -> Option<Device> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["active", "get", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(0))?;
            Some(Device::Target {
                action: TargetAction::ActiveGet,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["active", "set", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(1))?;
            let value = parse_bool_arg(&parsed.positionals[0])?;
            Some(Device::ActiveSet {
                value,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["chains", "list", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(0))?;
            Some(Device::Target {
                action: TargetAction::ChainsList,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["delete", ..] => {
            let parsed = parse_device_args(&args[1..], target_spec(0))?;
            Some(Device::Target {
                action: TargetAction::Delete,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["insert", ..] => {
            let parsed = parse_device_args(
                &args[1..],
                DeviceParseSpec {
                    allow_index: true,
                    expected_positionals: 1,
                    ..Default::default()
                },
            )?;
            Some(Device::Insert {
                name: parsed.positionals[0].clone(),
                index: parsed.index.unwrap_or(-1),
                track: parsed.track,
            })
        }
        ["learn", ..] => {
            let parsed = parse_device_args(
                &args[1..],
                DeviceParseSpec {
                    allow_device: true,
                    allow_learn: true,
                    expected_positionals: 0,
                    ..Default::default()
                },
            )?;
            Some(Device::Learn {
                track: parsed.track,
                device: parsed.device,
                name: parsed.name,
                duration_ms: parsed.duration_ms.unwrap_or(5000),
                interval_ms: parsed.interval_ms.unwrap_or(200),
                force: parsed.force,
            })
        }
        ["macro", "list", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(0))?;
            Some(Device::Target {
                action: TargetAction::MacroList,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["macro", "set", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(2))?;
            let macro_index = parse_int_arg(&parsed.positionals[0], true)?;
            let value = parse_signed_float_arg(&parsed.positionals[1])?;
            Some(Device::MacroSet {
                macro_index,
                value,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["move", ..] => {
            let parsed = parse_device_args(
                &args[1..],
                DeviceParseSpec {
                    allow_device: true,
                    allow_to_index: true,
                    expected_positionals: 0,
                    ..Default::default()
                },
            )?;
            Some(Device::Move {
                to_index: parsed.to_index?,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["parameter", "select", ..] => {
            let parsed = parse_device_args(&args[2..], param_spec())?;
            Some(Device::ParameterSelect {
                item: parsed.positionals[0].clone(),
                track: parsed.track,
                device: parsed.device,
                parameter: parsed.parameter,
            })
        }
        ["parameter", "set", ..] => {
            let parsed = parse_device_args(&args[2..], param_spec())?;
            let value = parse_signed_float_arg(&parsed.positionals[0])?;
            Some(Device::ParameterSet {
                value,
                track: parsed.track,
                device: parsed.device,
                parameter: parsed.parameter,
            })
        }
        ["parameter", "set-display", ..] => {
            let parsed = parse_device_args(&args[2..], param_spec())?;
            let value = parse_signed_float_arg(&parsed.positionals[0])?;
            Some(Device::ParameterSetDisplay {
                value,
                track: parsed.track,
                device: parsed.device,
                parameter: parsed.parameter,
            })
        }
        ["parameters", "list", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(0))?;
            Some(Device::Target {
                action: TargetAction::ParametersList,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["preset", "list", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(0))?;
            Some(Device::Target {
                action: TargetAction::PresetList,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["preset", "set", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(1))?;
            let preset_index = parse_int_arg(&parsed.positionals[0], true)?;
            Some(Device::PresetSet {
                preset_index,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["sidechain", "get", ..] => {
            let parsed = parse_device_args(&args[2..], target_spec(0))?;
            Some(Device::Target {
                action: TargetAction::SidechainGet,
                track: parsed.track,
                device: parsed.device,
            })
        }
        ["sidechain", "set", ..] => {
            let parsed = parse_device_args(
                &args[2..],
                DeviceParseSpec {
                    allow_device: true,
                    allow_sidechain: true,
                    expected_positionals: 0,
                    ..Default::default()
                },
            )?;
            Some(Device::SidechainSet {
                routing_type: parsed.routing_type?,
                routing_channel: parsed.routing_channel,
                track: parsed.track,
                device: parsed.device,
            })
        }
        _ => None,
    }
}

fn py_str_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Null => "None".to_string(),
        Value::Number(num) => {
            if let Some(f) = num.as_f64()
                && num.as_i64().is_none()
            {
                pystr::format_py_float(f)
            } else {
                num.to_string()
            }
        }
        other => other.to_string(),
    }
}

fn alias_from_parameter_name(parameter_name: Option<&str>) -> Result<Option<String>, Stop> {
    let Some(raw) = parameter_name else {
        return Ok(None);
    };
    let stripped = pystr::strip(raw);
    let Some(rest) = stripped.strip_prefix(PARAMETER_ALIAS_PREFIX) else {
        return Ok(None);
    };
    let alias = pystr::strip(rest);
    if alias.is_empty() {
        return Err(AppError::invalid_argument(
            "alias name must not be empty",
            "Use --parameter-name alias:<name> with a name saved by 'device learn'.",
        )
        .into());
    }
    Ok(Some(alias.to_string()))
}

fn resolve_parameter_ref(
    runtime: &Runtime,
    client_cell: &RefCell<Option<AbletonClient>>,
    track_ref: &Value,
    device_ref: &Value,
    opts: &ParameterRefOpts,
    allow_alias: bool,
) -> Result<Value, Stop> {
    if !allow_alias {
        return build_parameter_ref(opts);
    }
    let Some(alias) = alias_from_parameter_name(opts.parameter_name.as_deref())? else {
        return build_parameter_ref(opts);
    };

    let conflicting = [
        (opts.parameter_index.is_some(), "parameter-index"),
        (opts.parameter_query.is_some(), "parameter-query"),
        (opts.parameter_key.is_some(), "parameter-key"),
        (opts.parameter_ref.is_some(), "parameter-ref"),
    ]
    .into_iter()
    .find_map(|(present, flag)| present.then_some(flag));
    if let Some(flag) = conflicting {
        return Err(AppError::invalid_argument(
            format!("--parameter-name alias:<name> cannot be combined with --{flag}"),
            "Pass only --parameter-name alias:<name> when using an alias.",
        )
        .into());
    }

    let path = device_profiles::profile_path()?;
    let entry = device_profiles::resolve_alias_from(&path, &alias).map_err(|err| {
        AppError::invalid_argument(
            err.0,
            "Run 'device learn --name <alias>' first, or check the profile file.",
        )
    })?;

    let mut client_slot = client_cell.borrow_mut();
    if client_slot.is_none() {
        *client_slot = Some(runtime.client()?);
    }
    let client = client_slot.as_mut().expect("client initialized");
    let listing = call(
        client,
        "device_parameters_list",
        json!({ "track_ref": track_ref, "device_ref": device_ref }),
    )?;

    let actual_device = listing
        .get("device_name")
        .map(py_str_value)
        .unwrap_or_default();
    let actual_class = listing
        .get("class_name")
        .map(py_str_value)
        .unwrap_or_default();
    if actual_device != entry.device_name || actual_class != entry.class_name {
        return Err(AppError::invalid_argument(
            format!(
                "alias {} was learned on {} ({}), but this device is {} ({})",
                pystr::repr_str(&alias),
                pystr::repr_str(&entry.device_name),
                entry.class_name,
                pystr::repr_str(&actual_device),
                actual_class,
            ),
            "Re-learn the alias on this device, or pass an explicit parameter selector.",
        )
        .into());
    }

    let params = match listing.get("parameters") {
        None => &[][..],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => return Err(Stop::Fallback),
    };
    let mut matched_name: Option<String> = None;
    for item in params {
        let Some(obj) = item.as_object() else {
            return Err(Stop::Fallback);
        };
        let item_name = obj
            .get("name")
            .map(py_str_value)
            .unwrap_or_else(|| "None".to_string());
        if item_name == entry.parameter_name {
            matched_name = Some(item_name);
            break;
        }
    }
    let Some(matched) = matched_name else {
        return Err(AppError::invalid_argument(
            format!(
                "alias {} points to {}, which this device no longer exposes",
                pystr::repr_str(&alias),
                pystr::repr_str(&entry.parameter_name),
            ),
            "Re-learn the alias with 'device learn --name ...'.",
        )
        .into());
    };

    build_parameter_ref(&ParameterRefOpts {
        parameter_name: Some(matched),
        ..Default::default()
    })
}

fn run_device_target(
    runtime: &Runtime,
    command_name: &str,
    remote_command: &str,
    track: &DeviceTrackRefOpts,
    device: &DeviceRefOpts,
    extra: Map<String, Value>,
) -> Option<ExitCode> {
    let mut raw_map = Map::new();
    raw_map.insert("track_ref".into(), Value::Null);
    raw_map.insert("device_ref".into(), Value::Null);
    for (k, v) in &extra {
        raw_map.insert(k.clone(), v.clone());
    }
    let extra_for_resolve = extra.clone();
    execute_command_resolved(
        runtime,
        command_name,
        Value::Object(raw_map),
        move || {
            let mut resolved = Map::new();
            resolved.insert("track_ref".into(), build_device_track_ref(track)?);
            resolved.insert("device_ref".into(), build_device_ref(device)?);
            for (k, v) in extra_for_resolve {
                resolved.insert(k, v);
            }
            Ok(Value::Object(resolved))
        },
        move |resolved| {
            let mut client = runtime.client()?;
            executed(call(&mut client, remote_command, resolved.clone())?)
        },
    )
}

struct ParamCallSpec<'a> {
    command_name: &'a str,
    remote_command: &'a str,
    allow_alias: bool,
    extra_key: &'a str,
    extra_value: Value,
}

fn run_device_parameter(
    runtime: &Runtime,
    spec: ParamCallSpec<'_>,
    track: &DeviceTrackRefOpts,
    device: &DeviceRefOpts,
    parameter: &ParameterRefOpts,
) -> Option<ExitCode> {
    let client_cell: RefCell<Option<AbletonClient>> = RefCell::new(None);
    let mut raw_map = Map::new();
    raw_map.insert("track_ref".into(), Value::Null);
    raw_map.insert("device_ref".into(), Value::Null);
    raw_map.insert("parameter_ref".into(), Value::Null);
    raw_map.insert(spec.extra_key.into(), spec.extra_value.clone());

    execute_command_resolved(
        runtime,
        spec.command_name,
        Value::Object(raw_map),
        || {
            let track_ref = build_device_track_ref(track)?;
            let device_ref = build_device_ref(device)?;
            let parameter_ref = resolve_parameter_ref(
                runtime,
                &client_cell,
                &track_ref,
                &device_ref,
                parameter,
                spec.allow_alias,
            )?;
            let mut resolved = Map::new();
            resolved.insert("track_ref".into(), track_ref);
            resolved.insert("device_ref".into(), device_ref);
            resolved.insert("parameter_ref".into(), parameter_ref);
            resolved.insert(spec.extra_key.into(), spec.extra_value);
            Ok(Value::Object(resolved))
        },
        |resolved| {
            let mut client = match client_cell.borrow_mut().take() {
                Some(c) => c,
                None => runtime.client()?,
            };
            executed(call(&mut client, spec.remote_command, resolved.clone())?)
        },
    )
}

fn changed_parameters(
    baseline: &Map<String, Value>,
    current: &Map<String, Value>,
) -> Result<Vec<(i64, Value)>, Stop> {
    let current_params = match current.get("parameters") {
        None => &[][..],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => return Err(internal_error()),
    };
    let mut current_by_index: BTreeMap<i64, &Map<String, Value>> = BTreeMap::new();
    for item in current_params {
        let obj = item.as_object().ok_or_else(internal_error)?;
        let idx = obj
            .get("index")
            .and_then(Value::as_i64)
            .ok_or_else(internal_error)?;
        current_by_index.insert(idx, obj);
    }

    let baseline_params = match baseline.get("parameters") {
        None => &[][..],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => return Err(internal_error()),
    };
    let mut updates = Vec::new();
    for previous in baseline_params {
        let prev_obj = previous.as_object().ok_or_else(internal_error)?;
        let idx = prev_obj
            .get("index")
            .and_then(Value::as_i64)
            .ok_or_else(internal_error)?;
        let Some(latest) = current_by_index.get(&idx) else {
            continue;
        };
        let prev_val = prev_obj
            .get("value")
            .and_then(Value::as_f64)
            .ok_or_else(internal_error)?;
        let latest_val = latest
            .get("value")
            .and_then(Value::as_f64)
            .ok_or_else(internal_error)?;
        if (latest_val - prev_val).abs() > 1e-9 {
            let name = latest
                .get("name")
                .map(py_str_value)
                .ok_or_else(internal_error)?;
            let stable_ref = latest.get("stable_ref").cloned().unwrap_or(Value::Null);
            updates.push((
                idx,
                json!({
                    "index": idx,
                    "name": name,
                    "stable_ref": stable_ref,
                    "baseline_value": prev_obj["value"].clone(),
                    "value": latest["value"].clone(),
                }),
            ));
        }
    }
    Ok(updates)
}

pub fn execute(command: &Device, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        Device::Target {
            action,
            track,
            device,
        } => run_device_target(
            runtime,
            action.command_name(),
            action.remote_command(),
            track,
            device,
            Map::new(),
        ),
        Device::ActiveSet {
            value,
            track,
            device,
        } => {
            let mut extra = Map::new();
            extra.insert("value".into(), json!(value));
            run_device_target(
                runtime,
                "device active set",
                "device_active_set",
                track,
                device,
                extra,
            )
        }
        Device::MacroSet {
            macro_index,
            value,
            track,
            device,
        } => {
            let mut extra = Map::new();
            extra.insert("macro_index".into(), json!(macro_index));
            extra.insert("value".into(), json!(value));
            run_device_target(
                runtime,
                "device macro set",
                "device_macro_set",
                track,
                device,
                extra,
            )
        }
        Device::Move {
            to_index,
            track,
            device,
        } => {
            let mut extra = Map::new();
            extra.insert("to_index".into(), json!(to_index));
            run_device_target(runtime, "device move", "device_move", track, device, extra)
        }
        Device::Insert { name, index, track } => execute_command_resolved(
            runtime,
            "device insert",
            json!({
                "track_ref": null,
                "device_name": name,
                "index": index,
            }),
            || {
                Ok(json!({
                    "track_ref": build_device_track_ref(track)?,
                    "device_name": name,
                    "index": index,
                }))
            },
            |resolved| {
                let mut client = runtime.client()?;
                executed(call(&mut client, "device_insert", resolved.clone())?)
            },
        ),
        Device::PresetSet {
            preset_index,
            track,
            device,
        } => {
            let mut extra = Map::new();
            extra.insert("preset_index".into(), json!(preset_index));
            run_device_target(
                runtime,
                "device preset set",
                "device_preset_set",
                track,
                device,
                extra,
            )
        }
        Device::SidechainSet {
            routing_type,
            routing_channel,
            track,
            device,
        } => {
            let mut extra = Map::new();
            extra.insert("routing_type".into(), json!(routing_type));
            extra.insert("routing_channel".into(), json!(routing_channel));
            run_device_target(
                runtime,
                "device sidechain set",
                "device_sidechain_set",
                track,
                device,
                extra,
            )
        }
        Device::ParameterSelect {
            item,
            track,
            device,
            parameter,
        } => run_device_parameter(
            runtime,
            ParamCallSpec {
                command_name: "device parameter select",
                remote_command: "device_parameter_select",
                allow_alias: false,
                extra_key: "item",
                extra_value: json!(item),
            },
            track,
            device,
            parameter,
        ),
        Device::ParameterSet {
            value,
            track,
            device,
            parameter,
        } => run_device_parameter(
            runtime,
            ParamCallSpec {
                command_name: "device parameter set",
                remote_command: "set_device_parameter",
                allow_alias: true,
                extra_key: "value",
                extra_value: json!(value),
            },
            track,
            device,
            parameter,
        ),
        Device::ParameterSetDisplay {
            value,
            track,
            device,
            parameter,
        } => run_device_parameter(
            runtime,
            ParamCallSpec {
                command_name: "device parameter set-display",
                remote_command: "device_parameter_display_set",
                allow_alias: true,
                extra_key: "value",
                extra_value: json!(value),
            },
            track,
            device,
            parameter,
        ),
        Device::Learn {
            track,
            device,
            name,
            duration_ms,
            interval_ms,
            force,
        } => {
            let args = json!({
                "track_ref": null,
                "device_ref": null,
                "name": name,
                "duration_ms": duration_ms,
                "interval_ms": interval_ms,
            });
            execute_command(runtime, "device learn", args, || {
                if runtime.read_only {
                    return Err(AppError::read_only_violation("device learn").into());
                }
                if *duration_ms < 1 || *interval_ms < 1 || *interval_ms > *duration_ms {
                    return Err(AppError::invalid_argument(
                        format!(
                            "duration_ms must be >= 1 and interval_ms must be in [1, duration_ms], got {duration_ms}/{interval_ms}"
                        ),
                        "Use --duration-ms 5000 --interval-ms 200.",
                    )
                    .into());
                }
                let track_ref = build_device_track_ref(track)?;
                let device_ref = build_device_ref(device)?;
                let mut client = runtime.client()?;
                let list_args = json!({ "track_ref": track_ref, "device_ref": device_ref });
                let baseline = call(&mut client, "device_parameters_list", list_args.clone())?;
                // shortcut: polling misses fast back-and-forth moves, matching device.py.
                let deadline = Instant::now() + Duration::from_millis(*duration_ms as u64);
                let mut changed_map: BTreeMap<i64, Value> = BTreeMap::new();
                while Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(*interval_ms as u64));
                    let current = call(&mut client, "device_parameters_list", list_args.clone())?;
                    for (idx, entry) in changed_parameters(&baseline, &current)? {
                        changed_map.insert(idx, entry);
                    }
                }
                let changed: Vec<Value> = changed_map.into_values().collect();
                let profile = device_profiles::profile_path()?;
                let profile_str = profile.to_string_lossy().into_owned();

                if name.is_some() && changed.is_empty() {
                    return Err(AppError::with_code(
                        "INVALID_ARGUMENT",
                        "no parameter changed during the learn window",
                        Some(
                            "Move exactly one parameter in Live while device learn runs."
                                .to_string(),
                        ),
                        AppExitCode::InvalidArgument,
                        Some(output::object(json!({ "changed": changed }))),
                    )
                    .into());
                }
                let device_name_val = baseline.get("device_name").cloned().unwrap_or(Value::Null);
                let class_name_val = baseline.get("class_name").cloned().unwrap_or(Value::Null);
                let Some(raw_name) = name.as_deref() else {
                    return executed(output::object(json!({
                        "device_name": device_name_val,
                        "class_name": class_name_val,
                        "changed": changed,
                        "alias": null,
                        "profile": profile_str,
                    })));
                };
                if changed.len() != 1 {
                    return Err(AppError::with_code(
                        "INVALID_ARGUMENT",
                        format!(
                            "expected exactly one changed parameter, got {}",
                            changed.len()
                        ),
                        Some(
                            "Change one parameter at a time, or rerun without --name to inspect."
                                .to_string(),
                        ),
                        AppExitCode::InvalidArgument,
                        Some(output::object(json!({ "changed": changed }))),
                    )
                    .into());
                }
                let target = &changed[0];
                let device_name = baseline
                    .get("device_name")
                    .map(py_str_value)
                    .unwrap_or_default();
                let class_name = baseline
                    .get("class_name")
                    .map(py_str_value)
                    .unwrap_or_default();
                let parameter_name = target
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(internal_error)?
                    .to_string();
                let parameter_index = target
                    .get("index")
                    .and_then(Value::as_i64)
                    .ok_or_else(internal_error)?;
                let entry = AliasEntry {
                    class_name,
                    device_name,
                    parameter_index,
                    parameter_name,
                };
                let saved = device_profiles::save_alias_to(&profile, raw_name, entry, *force)
                    .map_err(|_| internal_error())?;
                executed(output::object(json!({
                    "device_name": device_name_val,
                    "class_name": class_name_val,
                    "changed": changed,
                    "alias": {
                        "name": pystr::strip(raw_name),
                        "device_name": saved.device_name,
                        "class_name": saved.class_name,
                        "parameter_name": saved.parameter_name,
                        "parameter_index": saved.parameter_index,
                    },
                    "profile": profile_str,
                })))
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_all_17_device_subcommands() {
        assert!(matches!(
            parse(&words("active get --track-index 0 --device-index 1")),
            Some(Device::Target {
                action: TargetAction::ActiveGet,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("active set false --track-index 0 --device-index 1")),
            Some(Device::ActiveSet { value: false, .. })
        ));
        assert!(matches!(
            parse(&words("chains list --track-index 0 --device-index 0")),
            Some(Device::Target {
                action: TargetAction::ChainsList,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("delete --main --device-index 3")),
            Some(Device::Target {
                action: TargetAction::Delete,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("insert Compressor --index 0 --track-name Vox")),
            Some(Device::Insert { name, index: 0, .. }) if name == "Compressor"
        ));
        assert!(matches!(
            parse(&words("insert Utility --main")),
            Some(Device::Insert { name, index: -1, .. }) if name == "Utility"
        ));
        assert!(matches!(
            parse(&words(
                "learn --track-index 0 --device-index 0 --name cutoff --duration-ms 5000 --force"
            )),
            Some(Device::Learn {
                name: Some(_),
                duration_ms: 5000,
                interval_ms: 200,
                force: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("macro list --track-index 0 --device-index 0")),
            Some(Device::Target {
                action: TargetAction::MacroList,
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "macro set 0 64.0 --track-index 0 --device-index 0"
            )),
            Some(Device::MacroSet {
                macro_index: 0,
                value,
                ..
            }) if value == 64.0
        ));
        assert!(matches!(
            parse(&words("move --to-index 0 --main --device-index 2")),
            Some(Device::Move { to_index: 0, .. })
        ));
        assert!(matches!(
            parse(&words(
                "parameter select RMS --track-name Bass --device-name Compressor --parameter-name Model"
            )),
            Some(Device::ParameterSelect { item, .. }) if item == "RMS"
        ));
        assert!(matches!(
            parse(&words(
                "parameter set 0.25 --track-index 0 --device-index 0 --parameter-index 0"
            )),
            Some(Device::ParameterSet { value, .. }) if value == 0.25
        ));
        assert!(matches!(
            parse(&words(
                "parameter set-display --main --device-name Comp --parameter-name Threshold -- -10"
            )),
            Some(Device::ParameterSetDisplay { value, .. }) if value == -10.0
        ));
        assert!(matches!(
            parse(&words(
                "parameters list --return-track-name A-Reverb --device-index 0"
            )),
            Some(Device::Target {
                action: TargetAction::ParametersList,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("preset list --track-name Vox --device-index 0")),
            Some(Device::Target {
                action: TargetAction::PresetList,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("preset set 2 --track-name Vox --device-index 0")),
            Some(Device::PresetSet {
                preset_index: 2,
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "sidechain get --track-name Bass --device-name Compressor"
            )),
            Some(Device::Target {
                action: TargetAction::SidechainGet,
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "sidechain set --type 1-Kick --channel PostFX --track-name Bass --device-name Comp"
            )),
            Some(Device::SidechainSet {
                routing_type,
                routing_channel: Some(ch),
                ..
            }) if routing_type == "1-Kick" && ch == "PostFX"
        ));
    }

    #[test]
    fn parse_declines_usage_errors_help_and_unknown_subcommands() {
        for line in [
            "",
            "--help",
            "parameter",
            "parameter --help",
            "insert",
            "insert Utility --device-index 0",
            "move --main --device-index 0",
            "sidechain set --track-name Bass --device-name Comp",
            "parameter set-display --main --device-name Comp --parameter-name Thresh -10",
            "active set maybe --track-index 0 --device-index 0",
            "learn --duration-ms 100 --force=true --track-index 0 --device-index 0",
            "unknown subcommand",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }

    #[test]
    fn alias_parsing_handles_empty_and_prefix() {
        assert_eq!(alias_from_parameter_name(None).ok().unwrap(), None);
        assert_eq!(
            alias_from_parameter_name(Some("Threshold")).ok().unwrap(),
            None
        );
        assert_eq!(
            alias_from_parameter_name(Some(" alias:cutoff "))
                .ok()
                .unwrap(),
            Some("cutoff".to_string())
        );
        assert!(matches!(
            alias_from_parameter_name(Some("alias:  ")),
            Err(Stop::Error(e)) if e.message == "alias name must not be empty"
        ));
    }
}
