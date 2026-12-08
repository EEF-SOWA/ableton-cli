//! Track, device, and parameter reference selectors, as in `src/ableton_cli/refs.py`.

use serde_json::{Value, json};

use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remote::parse_int_arg;

#[derive(Clone, Debug, Default)]
pub struct TrackRefOpts {
    pub track_index: Option<i64>,
    pub track_name: Option<String>,
    pub selected_track: bool,
    pub track_query: Option<String>,
    pub track_ref: Option<String>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default)]
pub struct DeviceTrackRefOpts {
    pub track: TrackRefOpts,
    pub return_track_index: Option<i64>,
    pub return_track_name: Option<String>,
    pub main: bool,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceRefOpts {
    pub device_index: Option<i64>,
    pub device_name: Option<String>,
    pub selected_device: bool,
    pub device_query: Option<String>,
    pub device_ref: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ParameterRefOpts {
    pub parameter_index: Option<i64>,
    pub parameter_name: Option<String>,
    pub parameter_query: Option<String>,
    pub parameter_key: Option<String>,
    pub parameter_ref: Option<String>,
}

fn require_non_negative(name: &str, value: i64) -> Result<i64, Stop> {
    if value < 0 {
        return Err(AppError::invalid_argument(
            format!("{name} must be >= 0, got {value}"),
            &format!("Use a non-negative {name} selector."),
        )
        .into());
    }
    Ok(value)
}

fn require_non_empty(name: &str, value: &str) -> Result<String, Stop> {
    let stripped = pystr::strip(value);
    if stripped.is_empty() {
        return Err(AppError::invalid_argument(
            format!("{name} must not be empty"),
            &format!("Pass a non-empty {name}."),
        )
        .into());
    }
    Ok(stripped.to_string())
}

fn select_one(kind: &str, mut selectors: Vec<Value>) -> Result<Value, Stop> {
    if selectors.len() != 1 {
        let hint = if kind != "parameter" {
            format!(
                "Choose exactly one of --{kind}-index, --{kind}-name, --selected-{kind}, --{kind}-query, or --{kind}-ref."
            )
        } else {
            "Choose exactly one of --parameter-index, --parameter-name, --parameter-query, --parameter-key, or --parameter-ref.".to_string()
        };
        return Err(AppError::invalid_argument(
            format!("Exactly one {kind} selector must be provided"),
            &hint,
        )
        .into());
    }
    Ok(selectors.pop().expect("len == 1"))
}

fn track_selectors(opts: &TrackRefOpts) -> Result<Vec<Value>, Stop> {
    let mut selectors = Vec::new();
    if let Some(index) = opts.track_index {
        selectors.push(json!({
            "mode": "index",
            "index": require_non_negative("track_index", index)?,
        }));
    }
    if let Some(ref name) = opts.track_name {
        selectors.push(json!({
            "mode": "name",
            "name": require_non_empty("track_name", name)?,
        }));
    }
    if opts.selected_track {
        selectors.push(json!({ "mode": "selected" }));
    }
    if let Some(ref query) = opts.track_query {
        selectors.push(json!({
            "mode": "query",
            "query": require_non_empty("track_query", query)?,
        }));
    }
    if let Some(ref stable_ref) = opts.track_ref {
        selectors.push(json!({
            "mode": "stable_ref",
            "stable_ref": require_non_empty("track_ref", stable_ref)?,
        }));
    }
    Ok(selectors)
}

pub fn build_track_ref(opts: &TrackRefOpts) -> Result<Value, Stop> {
    select_one("track", track_selectors(opts)?)
}

#[allow(dead_code)]
pub fn build_device_track_ref(opts: &DeviceTrackRefOpts) -> Result<Value, Stop> {
    let mut selectors = track_selectors(&opts.track)?;
    if let Some(index) = opts.return_track_index {
        selectors.push(json!({
            "mode": "return_index",
            "index": require_non_negative("return_track_index", index)?,
        }));
    }
    if let Some(ref name) = opts.return_track_name {
        selectors.push(json!({
            "mode": "return_name",
            "name": require_non_empty("return_track_name", name)?,
        }));
    }
    if opts.main {
        selectors.push(json!({ "mode": "main" }));
    }
    if selectors.len() != 1 {
        return Err(AppError::invalid_argument(
            "Exactly one track selector must be provided",
            "Choose exactly one of --track-index, --track-name, --selected-track, --track-query, --track-ref, --return-track-index, --return-track-name, or --main.",
        )
        .into());
    }
    Ok(selectors.pop().expect("len == 1"))
}

pub fn build_device_ref(opts: &DeviceRefOpts) -> Result<Value, Stop> {
    let mut selectors = Vec::new();
    if let Some(index) = opts.device_index {
        selectors.push(json!({
            "mode": "index",
            "index": require_non_negative("device_index", index)?,
        }));
    }
    if let Some(ref name) = opts.device_name {
        selectors.push(json!({
            "mode": "name",
            "name": require_non_empty("device_name", name)?,
        }));
    }
    if opts.selected_device {
        selectors.push(json!({ "mode": "selected" }));
    }
    if let Some(ref query) = opts.device_query {
        selectors.push(json!({
            "mode": "query",
            "query": require_non_empty("device_query", query)?,
        }));
    }
    if let Some(ref stable_ref) = opts.device_ref {
        selectors.push(json!({
            "mode": "stable_ref",
            "stable_ref": require_non_empty("device_ref", stable_ref)?,
        }));
    }
    select_one("device", selectors)
}

pub fn build_parameter_ref(opts: &ParameterRefOpts) -> Result<Value, Stop> {
    let mut selectors = Vec::new();
    if let Some(index) = opts.parameter_index {
        selectors.push(json!({
            "mode": "index",
            "index": require_non_negative("parameter_index", index)?,
        }));
    }
    if let Some(ref name) = opts.parameter_name {
        selectors.push(json!({
            "mode": "name",
            "name": require_non_empty("parameter_name", name)?,
        }));
    }
    if let Some(ref query) = opts.parameter_query {
        selectors.push(json!({
            "mode": "query",
            "query": require_non_empty("parameter_query", query)?,
        }));
    }
    if let Some(ref key) = opts.parameter_key {
        selectors.push(json!({
            "mode": "key",
            "key": require_non_empty("parameter_key", key)?,
        }));
    }
    if let Some(ref stable_ref) = opts.parameter_ref {
        selectors.push(json!({
            "mode": "stable_ref",
            "stable_ref": require_non_empty("parameter_ref", stable_ref)?,
        }));
    }
    select_one("parameter", selectors)
}

#[derive(Clone, Copy)]
pub struct RefParseSpec {
    pub allow_track: bool,
    pub allow_device: bool,
    pub allow_selected_device: bool,
    pub allow_parameter_full: bool,
    pub allow_parameter_key: bool,
    pub expected_positionals: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ParsedRefArgs {
    pub track: TrackRefOpts,
    pub device: DeviceRefOpts,
    pub parameter: ParameterRefOpts,
    pub positionals: Vec<String>,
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

/// Parses intermixed track/device/parameter selector options and positional arguments (supporting
/// `--opt val`, `--opt=val`, and `--` end-of-options). Returns `None` if an unmodeled/unknown
/// flag, duplicate option, invalid integer spelling, or wrong positional count appears.
pub fn parse_ref_args(args: &[String], spec: RefParseSpec) -> Option<ParsedRefArgs> {
    let mut out = ParsedRefArgs::default();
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

        match name {
            "--track-index" if spec.allow_track => {
                if out.track.track_index.is_some() {
                    return None;
                }
                let val = take_opt_val(inline, &mut iter)?;
                out.track.track_index = Some(parse_int_arg(val, true)?);
            }
            "--track-name" if spec.allow_track => {
                if out.track.track_name.is_some() {
                    return None;
                }
                out.track.track_name = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--selected-track" if spec.allow_track => {
                if inline.is_some() || out.track.selected_track {
                    return None;
                }
                out.track.selected_track = true;
            }
            "--track-query" if spec.allow_track => {
                if out.track.track_query.is_some() {
                    return None;
                }
                out.track.track_query = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--track-ref" if spec.allow_track => {
                if out.track.track_ref.is_some() {
                    return None;
                }
                out.track.track_ref = Some(take_opt_val(inline, &mut iter)?.to_string());
            }

            "--device-index" if spec.allow_device => {
                if out.device.device_index.is_some() {
                    return None;
                }
                let val = take_opt_val(inline, &mut iter)?;
                out.device.device_index = Some(parse_int_arg(val, true)?);
            }
            "--device-name" if spec.allow_device => {
                if out.device.device_name.is_some() {
                    return None;
                }
                out.device.device_name = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--selected-device" if spec.allow_device && spec.allow_selected_device => {
                if inline.is_some() || out.device.selected_device {
                    return None;
                }
                out.device.selected_device = true;
            }
            "--device-query" if spec.allow_device => {
                if out.device.device_query.is_some() {
                    return None;
                }
                out.device.device_query = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--device-ref" if spec.allow_device => {
                if out.device.device_ref.is_some() {
                    return None;
                }
                out.device.device_ref = Some(take_opt_val(inline, &mut iter)?.to_string());
            }

            "--parameter-index" if spec.allow_parameter_full => {
                if out.parameter.parameter_index.is_some() {
                    return None;
                }
                let val = take_opt_val(inline, &mut iter)?;
                out.parameter.parameter_index = Some(parse_int_arg(val, true)?);
            }
            "--parameter-name" if spec.allow_parameter_full => {
                if out.parameter.parameter_name.is_some() {
                    return None;
                }
                out.parameter.parameter_name = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--parameter-query" if spec.allow_parameter_full => {
                if out.parameter.parameter_query.is_some() {
                    return None;
                }
                out.parameter.parameter_query = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--parameter-key" if spec.allow_parameter_key => {
                if out.parameter.parameter_key.is_some() {
                    return None;
                }
                out.parameter.parameter_key = Some(take_opt_val(inline, &mut iter)?.to_string());
            }
            "--parameter-ref" if spec.allow_parameter_full => {
                if out.parameter.parameter_ref.is_some() {
                    return None;
                }
                out.parameter.parameter_ref = Some(take_opt_val(inline, &mut iter)?.to_string());
            }

            _ => return None,
        }
    }

    (out.positionals.len() == spec.expected_positionals).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn builds_expected_refs_and_rejects_missing_or_ambiguous() {
        let track = TrackRefOpts {
            track_index: Some(0),
            ..Default::default()
        };
        assert_eq!(
            build_track_ref(&track).ok().unwrap(),
            json!({"mode": "index", "index": 0})
        );

        let empty = TrackRefOpts::default();
        match build_track_ref(&empty) {
            Err(Stop::Error(e)) => {
                assert_eq!(e.message, "Exactly one track selector must be provided");
            }
            _ => panic!("expected error"),
        }

        let neg = DeviceRefOpts {
            device_index: Some(-2),
            ..Default::default()
        };
        match build_device_ref(&neg) {
            Err(Stop::Error(e)) => assert_eq!(e.message, "device_index must be >= 0, got -2"),
            _ => panic!("expected error"),
        }
    }

    #[test]
    fn parses_intermixed_options_and_double_dash() {
        let spec = RefParseSpec {
            allow_track: true,
            allow_device: true,
            allow_selected_device: true,
            allow_parameter_full: true,
            allow_parameter_key: true,
            expected_positionals: 1,
        };
        let parsed = parse_ref_args(
            &words("--track-index 0 --device-index=1 --parameter-index 7 -- -2.0"),
            spec,
        )
        .unwrap();
        assert_eq!(parsed.track.track_index, Some(0));
        assert_eq!(parsed.device.device_index, Some(1));
        assert_eq!(parsed.parameter.parameter_index, Some(7));
        assert_eq!(parsed.positionals, ["-2.0"]);

        // `--selected-device` disallowed for master effect
        let master_spec = RefParseSpec {
            allow_track: false,
            allow_device: true,
            allow_selected_device: false,
            allow_parameter_full: false,
            allow_parameter_key: true,
            expected_positionals: 0,
        };
        assert!(parse_ref_args(&words("--selected-device"), master_spec).is_none());
    }
}
