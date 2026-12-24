//! Clip automation envelope commands, as in `commands/clip/_envelope_commands.py`
//! and `envelope_shapes.py`.

use std::f64::consts::{E, PI};
use std::process::ExitCode;

use serde_json::{Value, json};

use crate::errors::{AppError, Stop};
use crate::notes::parse_envelope_points_json;
use crate::pystr;
use crate::refs::{DeviceRefOpts, ParameterRefOpts, build_device_ref, build_parameter_ref};
use crate::remote::{call, executed, parse_int_arg, parse_signed_float_arg};
use crate::runtime::{Runtime, execute_command};

use super::{parse_mixed_args, parse_track_clip_from_pos, take_val, validate_track_and_clip};

pub enum EnvelopeCmd {
    Set {
        track: i64,
        clip: i64,
        points_json: String,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
        mode: String,
    },
    Shape {
        track: i64,
        clip: i64,
        shape: String,
        from_value: f64,
        to_value: f64,
        start: f64,
        length: f64,
        resolution: i64,
        rate: f64,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
    Clear {
        track: i64,
        clip: i64,
        all: bool,
        device: DeviceRefOpts,
        parameter: ParameterRefOpts,
    },
}

fn apply_device_and_param_option<'a>(
    device: &mut DeviceRefOpts,
    parameter: &mut ParameterRefOpts,
    name: &str,
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<bool> {
    match name {
        "--device-index" => {
            if device.device_index.is_some() {
                return None;
            }
            device.device_index = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(true)
        }
        "--device-name" => {
            if device.device_name.is_some() {
                return None;
            }
            device.device_name = Some(take_val(inline, iter)?.to_string());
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
            device.device_query = Some(take_val(inline, iter)?.to_string());
            Some(true)
        }
        "--device-ref" => {
            if device.device_ref.is_some() {
                return None;
            }
            device.device_ref = Some(take_val(inline, iter)?.to_string());
            Some(true)
        }
        "--parameter-index" => {
            if parameter.parameter_index.is_some() {
                return None;
            }
            parameter.parameter_index = Some(parse_int_arg(take_val(inline, iter)?, true)?);
            Some(true)
        }
        "--parameter-name" => {
            if parameter.parameter_name.is_some() {
                return None;
            }
            parameter.parameter_name = Some(take_val(inline, iter)?.to_string());
            Some(true)
        }
        "--parameter-query" => {
            if parameter.parameter_query.is_some() {
                return None;
            }
            parameter.parameter_query = Some(take_val(inline, iter)?.to_string());
            Some(true)
        }
        "--parameter-key" => {
            if parameter.parameter_key.is_some() {
                return None;
            }
            parameter.parameter_key = Some(take_val(inline, iter)?.to_string());
            Some(true)
        }
        "--parameter-ref" => {
            if parameter.parameter_ref.is_some() {
                return None;
            }
            parameter.parameter_ref = Some(take_val(inline, iter)?.to_string());
            Some(true)
        }
        _ => Some(false),
    }
}

fn parse_set(rest: &[String]) -> Option<EnvelopeCmd> {
    let mut points_json: Option<String> = None;
    let mut mode: Option<String> = None;
    let mut device = DeviceRefOpts::default();
    let mut parameter = ParameterRefOpts::default();

    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_device_and_param_option(&mut device, &mut parameter, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--points-json" if points_json.is_none() => {
                points_json = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--mode" if mode.is_none() => {
                mode = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(EnvelopeCmd::Set {
        track,
        clip,
        points_json: points_json?,
        device,
        parameter,
        mode: mode.unwrap_or_else(|| "replace".to_string()),
    })
}

fn parse_shape(rest: &[String]) -> Option<EnvelopeCmd> {
    let mut shape: Option<String> = None;
    let mut from_value: Option<f64> = None;
    let mut to_value: Option<f64> = None;
    let mut start: Option<f64> = None;
    let mut length: Option<f64> = None;
    let mut resolution: Option<i64> = None;
    let mut rate: Option<f64> = None;
    let mut device = DeviceRefOpts::default();
    let mut parameter = ParameterRefOpts::default();

    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_device_and_param_option(&mut device, &mut parameter, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--shape" if shape.is_none() => {
                shape = Some(take_val(inline, iter)?.to_string());
                Some(())
            }
            "--from" if from_value.is_none() => {
                from_value = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--to" if to_value.is_none() => {
                to_value = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--start" if start.is_none() => {
                start = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--length" if length.is_none() => {
                length = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            "--resolution" if resolution.is_none() => {
                resolution = Some(parse_int_arg(take_val(inline, iter)?, true)?);
                Some(())
            }
            "--rate" if rate.is_none() => {
                rate = Some(parse_signed_float_arg(take_val(inline, iter)?)?);
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(EnvelopeCmd::Shape {
        track,
        clip,
        shape: shape?,
        from_value: from_value?,
        to_value: to_value?,
        start: start.unwrap_or(0.0),
        length: length.unwrap_or(4.0),
        resolution: resolution.unwrap_or(16),
        rate: rate.unwrap_or(1.0),
        device,
        parameter,
    })
}

fn parse_clear(rest: &[String]) -> Option<EnvelopeCmd> {
    let mut all = false;
    let mut device = DeviceRefOpts::default();
    let mut parameter = ParameterRefOpts::default();

    let pos = parse_mixed_args(rest, 2, |name, inline, iter| {
        if apply_device_and_param_option(&mut device, &mut parameter, name, inline, iter)? {
            return Some(());
        }
        match name {
            "--all" if inline.is_none() && !all => {
                all = true;
                Some(())
            }
            _ => None,
        }
    })?;
    let (track, clip) = parse_track_clip_from_pos(&pos)?;
    Some(EnvelopeCmd::Clear {
        track,
        clip,
        all,
        device,
        parameter,
    })
}

pub fn parse(tail: &[String]) -> Option<EnvelopeCmd> {
    let (sub, rest) = tail.split_first()?;
    match sub.as_str() {
        "set" => parse_set(rest),
        "shape" => parse_shape(rest),
        "clear" => parse_clear(rest),
        _ => None,
    }
}

/// Width of an lfo-square edge in beats (matches Python's envelope_shapes.SQUARE_EDGE_BEATS).
const SQUARE_EDGE_BEATS: f64 = 0.001;

fn generate_shape_points(
    shape: &str,
    from_value: f64,
    to_value: f64,
    start: f64,
    length: f64,
    resolution: i64,
    rate: f64,
) -> Result<Vec<Value>, Stop> {
    if !matches!(shape, "ramp" | "exp" | "scurve" | "lfo-sine" | "lfo-square") {
        let shown = pystr::repr_str(shape);
        return Err(AppError::invalid_argument(
            format!("shape must be one of ('ramp', 'exp', 'scurve', 'lfo-sine', 'lfo-square'), got {shown}"),
            "Use --shape ramp|exp|scurve|lfo-sine|lfo-square.",
        )
        .into());
    }
    if resolution < 1 {
        return Err(AppError::invalid_argument(
            "resolution must be >= 1",
            "Use --resolution >= 1 and --length > 0.",
        )
        .into());
    }
    if length <= 0.0 {
        return Err(AppError::invalid_argument(
            "length must be > 0",
            "Use --resolution >= 1 and --length > 0.",
        )
        .into());
    }
    if resolution > 100_000 {
        return Err(Stop::Fallback);
    }

    let res = resolution as usize;
    let periodic = matches!(shape, "lfo-sine" | "lfo-square");
    let mut points: Vec<Value> = Vec::with_capacity(res);
    for index in 0..res {
        let t_norm = if res == 1 {
            0.0
        } else if periodic {
            index as f64 / res as f64
        } else {
            index as f64 / (res - 1) as f64
        };
        let time = start + length * t_norm;
        let value = match shape {
            "lfo-sine" => {
                let phase = (t_norm * rate).rem_euclid(1.0);
                let mid = (from_value + to_value) / 2.0;
                let amplitude = (to_value - from_value) / 2.0;
                mid + amplitude * (2.0 * PI * phase).sin()
            }
            "lfo-square" => {
                let phase = (t_norm * rate).rem_euclid(1.0);
                if phase < 0.5 { from_value } else { to_value }
            }
            "ramp" => from_value + (to_value - from_value) * t_norm,
            "exp" => {
                let fraction = (t_norm.exp() - 1.0) / (E - 1.0);
                from_value + (to_value - from_value) * fraction
            }
            "scurve" => {
                let fraction = t_norm * t_norm * (3.0 - 2.0 * t_norm);
                from_value + (to_value - from_value) * fraction
            }
            _ => unreachable!(),
        };
        if !time.is_finite() || !value.is_finite() {
            return Err(Stop::Fallback);
        }
        // Breakpoints interpolate linearly: hold the old value until just before a square edge.
        if shape == "lfo-square"
            && let Some(prev) = points.last().and_then(|p| p["value"].as_f64())
            && prev != value
        {
            points.push(json!({ "time": time - SQUARE_EDGE_BEATS, "value": prev }));
        }
        points.push(json!({ "time": time, "value": value }));
    }
    Ok(points)
}

pub fn execute(cmd: &EnvelopeCmd, runtime: &Runtime) -> Option<ExitCode> {
    match cmd {
        EnvelopeCmd::Set {
            track,
            clip,
            points_json,
            device,
            parameter,
            mode,
        } => execute_command(
            runtime,
            "clip envelope set",
            json!({ "track": track, "clip": clip, "mode": mode }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let points = parse_envelope_points_json(points_json, false)?;
                let resolved_device_ref = build_device_ref(device)?;
                let resolved_parameter_ref = build_parameter_ref(parameter)?;
                if mode != "replace" {
                    let shown = pystr::repr_str(mode);
                    return Err(AppError::invalid_argument(
                        format!("mode must be 'replace', got {shown}"),
                        "Only mode=replace is currently supported.",
                    )
                    .into());
                }
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_envelope_set",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "device_ref": resolved_device_ref,
                        "parameter_ref": resolved_parameter_ref,
                        "points": points,
                        "mode": mode,
                    }),
                )?)
            },
        ),
        EnvelopeCmd::Shape {
            track,
            clip,
            shape,
            from_value,
            to_value,
            start,
            length,
            resolution,
            rate,
            device,
            parameter,
        } => execute_command(
            runtime,
            "clip envelope shape",
            json!({
                "track": track,
                "clip": clip,
                "shape": shape,
                "from": from_value,
                "to": to_value,
                "start": start,
                "length": length,
                "resolution": resolution,
                "rate": rate,
            }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let points = generate_shape_points(
                    shape,
                    *from_value,
                    *to_value,
                    *start,
                    *length,
                    *resolution,
                    *rate,
                )?;
                let resolved_device_ref = build_device_ref(device)?;
                let resolved_parameter_ref = build_parameter_ref(parameter)?;
                let mut client = runtime.client()?;
                executed(call(
                    &mut client,
                    "clip_envelope_set",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "device_ref": resolved_device_ref,
                        "parameter_ref": resolved_parameter_ref,
                        "points": points,
                        "mode": "replace",
                    }),
                )?)
            },
        ),
        EnvelopeCmd::Clear {
            track,
            clip,
            all,
            device,
            parameter,
        } => execute_command(
            runtime,
            "clip envelope clear",
            json!({ "track": track, "clip": clip, "all": all }),
            || {
                let (valid_track, valid_clip) = validate_track_and_clip(*track, *clip)?;
                let mut client = runtime.client()?;
                if *all {
                    return executed(call(
                        &mut client,
                        "clip_envelope_clear",
                        json!({ "track": valid_track, "clip": valid_clip, "clear_all": true }),
                    )?);
                }
                let resolved_device_ref = build_device_ref(device)?;
                let resolved_parameter_ref = build_parameter_ref(parameter)?;
                executed(call(
                    &mut client,
                    "clip_envelope_clear",
                    json!({
                        "track": valid_track,
                        "clip": valid_clip,
                        "clear_all": false,
                        "device_ref": resolved_device_ref,
                        "parameter_ref": resolved_parameter_ref,
                    }),
                )?)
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
    fn parse_and_shape_generation_work_as_expected() {
        assert!(matches!(
            parse(&words(
                "set 0 0 --points-json [] --device-index 0 --parameter-key cutoff"
            )),
            Some(EnvelopeCmd::Set {
                track: 0,
                clip: 0,
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "shape 0 0 --device-index 0 --parameter-key cutoff --shape ramp --from 0.1 --to 0.9"
            )),
            Some(EnvelopeCmd::Shape {
                track: 0,
                clip: 0,
                resolution: 16,
                ..
            })
        ));
        assert!(matches!(
            parse(&words("clear 0 0 --all")),
            Some(EnvelopeCmd::Clear {
                track: 0,
                clip: 0,
                all: true,
                ..
            })
        ));
        let pts = generate_shape_points("ramp", 0.0, 1.0, 0.0, 4.0, 3, 1.0)
            .ok()
            .unwrap();
        assert_eq!(pts.len(), 3);
        assert_eq!(pts[0], json!({"time": 0.0, "value": 0.0}));
        assert_eq!(pts[2], json!({"time": 4.0, "value": 1.0}));
        assert!(parse(&words("clear 0 0 --help")).is_none());
        let sq = generate_shape_points("lfo-square", 0.0, 1.0, 0.0, 4.0, 4, 1.0)
            .ok()
            .unwrap();
        let pairs: Vec<(f64, f64)> = sq
            .iter()
            .map(|p| (p["time"].as_f64().unwrap(), p["value"].as_f64().unwrap()))
            .collect();
        assert_eq!(
            pairs,
            vec![(0.0, 0.0), (1.0, 0.0), (1.999, 0.0), (2.0, 1.0), (3.0, 1.0)]
        );
    }
}
