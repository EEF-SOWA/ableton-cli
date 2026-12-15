//! The `set` offline `.als` command group, as in `src/ableton_cli/commands/liveset.py`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::liveset::diff::diff_live_sets;
use crate::liveset::document::load_live_set;
use crate::liveset::inspect::inspect_live_set;
use crate::liveset::lint::{lint_live_set, require_no_errors};
use crate::liveset::ops::automation::{
    AutomationScope, generate_curved_shape_points, generate_shape_points, parse_points_json,
    write_automation,
};
use crate::liveset::ops::clip_audio::replace_clip_audio;
use crate::liveset::ops::follow_actions::write_follow_action;
use crate::liveset::ops::groups::create_group;
use crate::liveset::ops::locators::{parse_locators_json, replace_locators};
use crate::liveset::ops::modulators::map_lfo;
use crate::liveset::ops::plugin_params::{
    configure_plugin_parameters, list_plugin_parameters, load_plugin_preset,
};
use crate::liveset::ops::tempo::write_tempo;
use crate::liveset::plugins_db::list_scanned_plugins;
use crate::liveset::save::{require_new_output, save_live_set};
use crate::pystr;
use crate::remote::{executed, parse_int_arg, parse_signed_float_arg, parse_value_options};
use crate::runtime::{Runtime, execute_command};

pub enum SetCommand {
    Inspect {
        path: String,
    },
    Lint {
        path: String,
    },
    Diff {
        from_path: String,
        to_path: String,
    },
    PluginsList {
        db: Option<String>,
        fmt: String,
        query: Option<String>,
        include_disabled: bool,
    },
    PluginsParams {
        path: String,
        device_index: i64,
        selector: TrackSelector,
        available: bool,
        db: Option<String>,
    },
    PluginsConfigure {
        path: String,
        out: String,
        device_index: i64,
        parameters: Vec<String>,
        selector: TrackSelector,
        db: Option<String>,
    },
    PluginsPreset {
        path: String,
        out: String,
        device_index: i64,
        preset: String,
        selector: TrackSelector,
    },
    ModulatorMap {
        path: String,
        out: String,
        device_index: i64,
        slot: i64,
        target: String,
        selector: TrackSelector,
        target_selector: TrackSelector,
    },
    AutomationWrite {
        path: String,
        out: String,
        target: String,
        points_json: String,
        track_index: Option<i64>,
        track_name: Option<String>,
        return_track_index: Option<i64>,
        main: bool,
    },
    AutomationShape {
        path: String,
        out: String,
        target: String,
        shape: String,
        from_value: f64,
        to_value: f64,
        start: f64,
        length: f64,
        resolution: i64,
        rate: f64,
        curved: bool,
        track_index: Option<i64>,
        track_name: Option<String>,
        return_track_index: Option<i64>,
        main: bool,
    },
    LocatorsReplace {
        path: String,
        out: String,
        locators_json: String,
    },
    ClipReplaceAudio {
        path: String,
        out: String,
        audio_path: String,
        track_index: Option<i64>,
        track_name: Option<String>,
        scene: Option<i64>,
        start: Option<f64>,
        clamp_markers: bool,
    },
    FollowAction {
        path: String,
        out: String,
        track_index: Option<i64>,
        track_name: Option<String>,
        scene: Option<i64>,
        start: Option<f64>,
        action_a: Option<String>,
        action_b: Option<String>,
        chance_a: Option<f64>,
        chance_b: Option<f64>,
        time: Option<f64>,
        linked: Option<bool>,
        enabled: Option<bool>,
    },
    GroupCreate {
        path: String,
        out: String,
        name: String,
        track_indices: Vec<i64>,
        color: i64,
    },
    TempoSet {
        path: String,
        out: String,
        bpm: f64,
        keep_seconds: bool,
        anchor_beat: Option<f64>,
        anchor_to: Option<f64>,
    },
}

/// `--track-index` / `--track-name` / `--return-track-index` / `--main` (or their `--target-` forms).
#[derive(Default)]
pub struct TrackSelector {
    track_index: Option<i64>,
    track_name: Option<String>,
    return_track_index: Option<i64>,
    main: bool,
}

impl TrackSelector {
    /// Consumes `name` if it is one of the selector options with `prefix`; None on a bad value.
    fn take<'a>(
        &mut self,
        prefix: &str,
        name: &str,
        inline: Option<&'a str>,
        iter: &mut std::slice::Iter<'a, String>,
    ) -> Option<bool> {
        let Some(option) = name.strip_prefix(prefix) else {
            return Some(false);
        };
        match option {
            "track-index" if self.track_index.is_none() => {
                self.track_index = Some(parse_int_arg(take_val(inline, iter)?, false)?);
            }
            "track-name" if self.track_name.is_none() => {
                self.track_name = Some(take_val(inline, iter)?.to_string());
            }
            "return-track-index" if self.return_track_index.is_none() => {
                self.return_track_index = Some(parse_int_arg(take_val(inline, iter)?, false)?);
            }
            "main" if inline.is_none() && !self.main => self.main = true,
            _ => return Some(false),
        }
        Some(true)
    }

    fn scope(&self) -> Result<AutomationScope, Stop> {
        automation_scope(
            self.track_index,
            self.track_name.as_deref(),
            self.return_track_index,
            self.main,
        )
    }

    fn insert_args(&self, args: &mut Map<String, Value>, prefix: &str) {
        args.insert(format!("{prefix}track_index"), json!(self.track_index));
        args.insert(format!("{prefix}track_name"), json!(self.track_name));
        args.insert(
            format!("{prefix}return_track_index"),
            json!(self.return_track_index),
        );
        args.insert(format!("{prefix}main"), json!(self.main));
    }
}

fn split_option(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

fn take_val<'a>(
    inline: Option<&'a str>,
    iter: &mut std::slice::Iter<'a, String>,
) -> Option<&'a str> {
    match inline {
        Some(v) => Some(v),
        None => iter.next().map(String::as_str),
    }
}

pub fn parse(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "inspect" => {
            let values = parse_value_options(rest, &["--path"])?;
            let [Some(path)] = values.as_slice() else {
                return None;
            };
            Some(SetCommand::Inspect { path: path.clone() })
        }
        "lint" => {
            let values = parse_value_options(rest, &["--path"])?;
            let [Some(path)] = values.as_slice() else {
                return None;
            };
            Some(SetCommand::Lint { path: path.clone() })
        }
        "diff" => {
            let values = parse_value_options(rest, &["--from", "--to"])?;
            let [Some(from_path), Some(to_path)] = values.as_slice() else {
                return None;
            };
            Some(SetCommand::Diff {
                from_path: from_path.clone(),
                to_path: to_path.clone(),
            })
        }
        "plugins" => parse_plugins(rest),
        "automation" => parse_automation(rest),
        "locators" => parse_locators(rest),
        "clip" => parse_clip(rest),
        "follow-action" => parse_follow_action(rest),
        "group" => parse_group(rest),
        "tempo" => parse_tempo(rest),
        "modulator" => parse_modulator(rest),
        _ => None,
    }
}

fn parse_plugins(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "list" => {}
        "params" | "configure" | "preset" => return parse_plugin_device(sub, rest),
        _ => return None,
    }
    let mut db: Option<String> = None;
    let mut fmt: Option<String> = None;
    let mut query: Option<String> = None;
    let mut include_disabled = false;

    let mut iter = rest.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--db" if db.is_none() => db = Some(take_val(inline, &mut iter)?.to_string()),
            "--format" if fmt.is_none() => fmt = Some(take_val(inline, &mut iter)?.to_string()),
            "--query" if query.is_none() => query = Some(take_val(inline, &mut iter)?.to_string()),
            "--include-disabled" if inline.is_none() && !include_disabled => {
                include_disabled = true;
            }
            _ => return None,
        }
    }
    Some(SetCommand::PluginsList {
        db,
        fmt: fmt.unwrap_or_else(|| "all".to_string()),
        query,
        include_disabled,
    })
}

fn parse_plugin_device(sub: &str, args: &[String]) -> Option<SetCommand> {
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut device_index: Option<i64> = None;
    let mut parameters: Vec<String> = Vec::new();
    let mut preset: Option<String> = None;
    let mut available = false;
    let mut db: Option<String> = None;
    let mut selector = TrackSelector::default();
    let writes = sub != "params";

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        if selector.take("--", name, inline, &mut iter)? {
            continue;
        }
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if writes && out.is_none() => {
                out = Some(take_val(inline, &mut iter)?.to_string())
            }
            "--device-index" if device_index.is_none() => {
                device_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--parameter" if sub == "configure" => {
                parameters.push(take_val(inline, &mut iter)?.to_string());
            }
            "--preset" if sub == "preset" && preset.is_none() => {
                preset = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--available" if sub == "params" && inline.is_none() && !available => available = true,
            "--db" if sub != "preset" && db.is_none() => {
                db = Some(take_val(inline, &mut iter)?.to_string())
            }
            _ => return None,
        }
    }

    let path = path?;
    let device_index = device_index?;
    match sub {
        "params" => Some(SetCommand::PluginsParams {
            path,
            device_index,
            selector,
            available,
            db,
        }),
        "configure" if !parameters.is_empty() => Some(SetCommand::PluginsConfigure {
            path,
            out: out?,
            device_index,
            parameters,
            selector,
            db,
        }),
        "preset" => Some(SetCommand::PluginsPreset {
            path,
            out: out?,
            device_index,
            preset: preset?,
            selector,
        }),
        _ => None,
    }
}

fn parse_modulator(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    if sub != "map" {
        return None;
    }
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut device_index: Option<i64> = None;
    let mut slot: Option<i64> = None;
    let mut target: Option<String> = None;
    let mut selector = TrackSelector::default();
    let mut target_selector = TrackSelector::default();

    let mut iter = rest.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        if target_selector.take("--target-", name, inline, &mut iter)?
            || selector.take("--", name, inline, &mut iter)?
        {
            continue;
        }
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--device-index" if device_index.is_none() => {
                device_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--slot" if slot.is_none() => {
                slot = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?)
                    .filter(|s| (1..=8).contains(s));
                slot?;
            }
            "--target" if target.is_none() => {
                target = Some(take_val(inline, &mut iter)?.to_string())
            }
            _ => return None,
        }
    }

    Some(SetCommand::ModulatorMap {
        path: path?,
        out: out?,
        device_index: device_index?,
        slot: slot?,
        target: target?,
        selector,
        target_selector,
    })
}

fn parse_automation(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "write" => parse_automation_write(rest),
        "shape" => parse_automation_shape(rest),
        _ => None,
    }
}

fn parse_automation_write(args: &[String]) -> Option<SetCommand> {
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut target: Option<String> = None;
    let mut points_json: Option<String> = None;
    let mut track_index: Option<i64> = None;
    let mut track_name: Option<String> = None;
    let mut return_track_index: Option<i64> = None;
    let mut main = false;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--target" if target.is_none() => {
                target = Some(take_val(inline, &mut iter)?.to_string())
            }
            "--points-json" if points_json.is_none() => {
                points_json = Some(take_val(inline, &mut iter)?.to_string())
            }
            "--track-index" if track_index.is_none() => {
                track_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--track-name" if track_name.is_none() => {
                track_name = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--return-track-index" if return_track_index.is_none() => {
                return_track_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--main" if inline.is_none() && !main => main = true,
            _ => return None,
        }
    }

    Some(SetCommand::AutomationWrite {
        path: path?,
        out: out?,
        target: target?,
        points_json: points_json?,
        track_index,
        track_name,
        return_track_index,
        main,
    })
}

fn parse_automation_shape(args: &[String]) -> Option<SetCommand> {
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut target: Option<String> = None;
    let mut shape: Option<String> = None;
    let mut from_value: Option<f64> = None;
    let mut to_value: Option<f64> = None;
    let mut start: Option<f64> = None;
    let mut length: Option<f64> = None;
    let mut resolution: Option<i64> = None;
    let mut rate: Option<f64> = None;
    let mut curved = false;
    let mut track_index: Option<i64> = None;
    let mut track_name: Option<String> = None;
    let mut return_track_index: Option<i64> = None;
    let mut main = false;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--target" if target.is_none() => {
                target = Some(take_val(inline, &mut iter)?.to_string())
            }
            "--shape" if shape.is_none() => shape = Some(take_val(inline, &mut iter)?.to_string()),
            "--from" if from_value.is_none() => {
                from_value = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--to" if to_value.is_none() => {
                to_value = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--start" if start.is_none() => {
                start = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--length" if length.is_none() => {
                length = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--resolution" if resolution.is_none() => {
                resolution = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--rate" if rate.is_none() => {
                rate = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--curved" if inline.is_none() && !curved => curved = true,
            "--track-index" if track_index.is_none() => {
                track_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--track-name" if track_name.is_none() => {
                track_name = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--return-track-index" if return_track_index.is_none() => {
                return_track_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--main" if inline.is_none() && !main => main = true,
            _ => return None,
        }
    }

    Some(SetCommand::AutomationShape {
        path: path?,
        out: out?,
        target: target?,
        shape: shape?,
        from_value: from_value?,
        to_value: to_value?,
        start: start.unwrap_or(0.0),
        length: length.unwrap_or(4.0),
        resolution: resolution.unwrap_or(16),
        rate: rate.unwrap_or(1.0),
        curved,
        track_index,
        track_name,
        return_track_index,
        main,
    })
}

fn parse_locators(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    if sub != "replace" {
        return None;
    }
    let values = parse_value_options(rest, &["--path", "--out", "--locators-json"])?;
    let [Some(path), Some(out), Some(locators_json)] = values.as_slice() else {
        return None;
    };
    Some(SetCommand::LocatorsReplace {
        path: path.clone(),
        out: out.clone(),
        locators_json: locators_json.clone(),
    })
}

fn parse_clip(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    if sub != "replace-audio" {
        return None;
    }
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut audio_path: Option<String> = None;
    let mut track_index: Option<i64> = None;
    let mut track_name: Option<String> = None;
    let mut scene: Option<i64> = None;
    let mut start: Option<f64> = None;
    let mut clamp_markers = false;

    let mut iter = rest.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--audio-path" if audio_path.is_none() => {
                audio_path = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--track-index" if track_index.is_none() => {
                track_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--track-name" if track_name.is_none() => {
                track_name = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--scene" if scene.is_none() => {
                scene = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--start" if start.is_none() => {
                let v = parse_signed_float_arg(take_val(inline, &mut iter)?)?;
                if v < 0.0 {
                    return None;
                }
                start = Some(v);
            }
            "--clamp-markers" if inline.is_none() && !clamp_markers => clamp_markers = true,
            _ => return None,
        }
    }

    Some(SetCommand::ClipReplaceAudio {
        path: path?,
        out: out?,
        audio_path: audio_path?,
        track_index,
        track_name,
        scene,
        start,
        clamp_markers,
    })
}

fn parse_follow_action(args: &[String]) -> Option<SetCommand> {
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut track_index: Option<i64> = None;
    let mut track_name: Option<String> = None;
    let mut scene: Option<i64> = None;
    let mut start: Option<f64> = None;
    let mut action_a: Option<String> = None;
    let mut action_b: Option<String> = None;
    let mut chance_a: Option<f64> = None;
    let mut chance_b: Option<f64> = None;
    let mut time: Option<f64> = None;
    let mut linked: Option<bool> = None;
    let mut enabled: Option<bool> = None;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--track-index" if track_index.is_none() => {
                track_index = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--track-name" if track_name.is_none() => {
                track_name = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--scene" if scene.is_none() => {
                scene = Some(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--start" if start.is_none() => {
                let v = parse_signed_float_arg(take_val(inline, &mut iter)?)?;
                if v < 0.0 {
                    return None;
                }
                start = Some(v);
            }
            "--action-a" if action_a.is_none() => {
                action_a = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--action-b" if action_b.is_none() => {
                action_b = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--chance-a" if chance_a.is_none() => {
                let v = parse_signed_float_arg(take_val(inline, &mut iter)?)?;
                if !(0.0..=100.0).contains(&v) {
                    return None;
                }
                chance_a = Some(v);
            }
            "--chance-b" if chance_b.is_none() => {
                let v = parse_signed_float_arg(take_val(inline, &mut iter)?)?;
                if !(0.0..=100.0).contains(&v) {
                    return None;
                }
                chance_b = Some(v);
            }
            "--time" if time.is_none() => {
                let v = parse_signed_float_arg(take_val(inline, &mut iter)?)?;
                if v < 0.0 {
                    return None;
                }
                time = Some(v);
            }
            "--linked" if inline.is_none() => linked = Some(true),
            "--unlinked" if inline.is_none() => linked = Some(false),
            "--enabled" if inline.is_none() => enabled = Some(true),
            "--disabled" if inline.is_none() => enabled = Some(false),
            _ => return None,
        }
    }

    Some(SetCommand::FollowAction {
        path: path?,
        out: out?,
        track_index,
        track_name,
        scene,
        start,
        action_a,
        action_b,
        chance_a,
        chance_b,
        time,
        linked,
        enabled,
    })
}

fn parse_group(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    if sub != "create" {
        return None;
    }
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut name: Option<String> = None;
    let mut track_indices: Vec<i64> = Vec::new();
    let mut color: Option<i64> = None;

    let mut iter = rest.iter();
    while let Some(token) = iter.next() {
        let (opt, inline) = split_option(token);
        match opt {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--name" if name.is_none() => name = Some(take_val(inline, &mut iter)?.to_string()),
            "--track-index" => {
                track_indices.push(parse_int_arg(take_val(inline, &mut iter)?, false)?);
            }
            "--color" if color.is_none() => {
                color = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            _ => return None,
        }
    }
    if track_indices.is_empty() {
        return None;
    }

    Some(SetCommand::GroupCreate {
        path: path?,
        out: out?,
        name: name?,
        track_indices,
        color: color.unwrap_or(0),
    })
}

fn parse_tempo(args: &[String]) -> Option<SetCommand> {
    let (sub, rest) = args.split_first()?;
    if sub != "set" {
        return None;
    }
    let mut path: Option<String> = None;
    let mut out: Option<String> = None;
    let mut bpm: Option<f64> = None;
    let mut keep_seconds = false;
    let mut anchor_beat: Option<f64> = None;
    let mut anchor_to: Option<f64> = None;

    let mut iter = rest.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--bpm" if bpm.is_none() => {
                bpm = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--keep-seconds" if inline.is_none() && !keep_seconds => keep_seconds = true,
            "--anchor-beat" if anchor_beat.is_none() => {
                anchor_beat = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--anchor-to" if anchor_to.is_none() => {
                anchor_to = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            _ => return None,
        }
    }

    Some(SetCommand::TempoSet {
        path: path?,
        out: out?,
        bpm: bpm?,
        keep_seconds,
        anchor_beat,
        anchor_to,
    })
}

fn require_writable(runtime: &Runtime, command: &str) -> Result<(), Stop> {
    if runtime.read_only {
        return Err(AppError::read_only_violation(command).into());
    }
    Ok(())
}

fn automation_scope(
    track_index: Option<i64>,
    track_name: Option<&str>,
    return_track_index: Option<i64>,
    main: bool,
) -> Result<AutomationScope, Stop> {
    let mut chosen = Vec::new();
    if track_index.is_some() {
        chosen.push("--track-index");
    }
    if track_name.is_some() {
        chosen.push("--track-name");
    }
    if return_track_index.is_some() {
        chosen.push("--return-track-index");
    }
    if main {
        chosen.push("--main");
    }
    if chosen.len() != 1 {
        let shown = if chosen.is_empty() {
            "none".to_string()
        } else {
            let quoted: Vec<String> = chosen.iter().map(|s| format!("'{s}'")).collect();
            format!("[{}]", quoted.join(", "))
        };
        return Err(AppError::invalid_argument(
            format!("Pass exactly one track selector, got {shown}"),
            "Use one of --track-index, --track-name, --return-track-index or --main.",
        )
        .into());
    }
    if main {
        return Ok(AutomationScope::Main);
    }
    if let Some(idx) = return_track_index {
        return Ok(AutomationScope::Return { index: idx });
    }
    Ok(AutomationScope::Track {
        index: track_index,
        name: track_name.map(str::to_string),
    })
}

fn merge_path_out(path: &str, out: &str, summary: Map<String, Value>) -> Map<String, Value> {
    let mut result = Map::new();
    result.insert("path".into(), json!(path));
    result.insert("out".into(), json!(out));
    for (k, v) in summary {
        result.insert(k, v);
    }
    result
}

fn target_scope(scope: &AutomationScope, target: &TrackSelector) -> Result<AutomationScope, Stop> {
    let given = [
        target.track_index.is_some(),
        target.track_name.is_some(),
        target.return_track_index.is_some(),
        target.main,
    ]
    .iter()
    .filter(|g| **g)
    .count();
    if given == 0 {
        return Ok(scope.clone());
    }
    if given > 1 {
        return Err(AppError::invalid_argument(
            "Pass at most one target track selector",
            "Use one of --target-track-index, --target-track-name, --target-return-track-index or --target-main.",
        )
        .into());
    }
    target.scope()
}

/// Runs a `set` write: read-only guard, scope, new-output check, load, mutate, save.
fn write_set(
    runtime: &Runtime,
    command: &str,
    path: &str,
    out: &str,
    selector: &TrackSelector,
    mutate: impl FnOnce(
        &mut crate::liveset::document::LiveSetDocument,
        &AutomationScope,
    ) -> Result<Map<String, Value>, Stop>,
) -> Result<crate::commands::Executed, Stop> {
    require_writable(runtime, command)?;
    let scope = selector.scope()?;
    require_new_output(path, out)?;
    let mut doc = load_live_set(path)?;
    let summary = mutate(&mut doc, &scope)?;
    save_live_set(&doc, out)?;
    executed(merge_path_out(path, out, summary))
}

pub fn execute(command: &SetCommand, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        SetCommand::Inspect { path } => {
            let path_str = pystr::path_str(path);
            let args = json!({ "path": path_str });
            execute_command(runtime, "set inspect", args, || {
                let doc = load_live_set(&path_str)?;
                executed(inspect_live_set(&doc)?)
            })
        }
        SetCommand::Lint { path } => {
            let path_str = pystr::path_str(path);
            let args = json!({ "path": path_str });
            execute_command(runtime, "set lint", args, || {
                let doc = load_live_set(&path_str)?;
                executed(require_no_errors(lint_live_set(&doc))?)
            })
        }
        SetCommand::Diff { from_path, to_path } => {
            let from_str = pystr::path_str(from_path);
            let to_str = pystr::path_str(to_path);
            let args = json!({ "from": from_str, "to": to_str });
            execute_command(runtime, "set diff", args, || {
                let before = load_live_set(&from_str)?;
                let after = load_live_set(&to_str)?;
                executed(diff_live_sets(&before, &after)?)
            })
        }
        SetCommand::PluginsList {
            db,
            fmt,
            query,
            include_disabled,
        } => {
            let db_str = db.as_deref().map(pystr::path_str);
            let args = json!({
                "db": db_str,
                "format": fmt,
                "query": query,
                "include_disabled": include_disabled,
            });
            execute_command(runtime, "set plugins list", args, || {
                executed(list_scanned_plugins(
                    db_str.as_deref(),
                    fmt,
                    query.as_deref(),
                    *include_disabled,
                )?)
            })
        }
        SetCommand::PluginsParams {
            path,
            device_index,
            selector,
            available,
            db,
        } => {
            let path_str = pystr::path_str(path);
            let db_str = db.as_deref().map(pystr::path_str);
            let mut args = Map::new();
            args.insert("path".into(), json!(path_str));
            args.insert("device_index".into(), json!(device_index));
            selector.insert_args(&mut args, "");
            args.insert("available".into(), json!(available));
            args.insert("db".into(), json!(db_str));
            execute_command(runtime, "set plugins params", Value::Object(args), || {
                let scope = selector.scope()?;
                let doc = load_live_set(&path_str)?;
                executed(list_plugin_parameters(
                    &doc,
                    &scope,
                    *device_index,
                    *available,
                    db_str.as_deref(),
                )?)
            })
        }
        SetCommand::PluginsConfigure {
            path,
            out,
            device_index,
            parameters,
            selector,
            db,
        } => {
            let command = "set plugins configure";
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let db_str = db.as_deref().map(pystr::path_str);
            let mut args = Map::new();
            args.insert("path".into(), json!(path_str));
            args.insert("out".into(), json!(out_str));
            args.insert("device_index".into(), json!(device_index));
            args.insert("parameter".into(), json!(parameters));
            selector.insert_args(&mut args, "");
            args.insert("db".into(), json!(db_str));
            execute_command(runtime, command, Value::Object(args), || {
                write_set(
                    runtime,
                    command,
                    &path_str,
                    &out_str,
                    selector,
                    |doc, scope| {
                        configure_plugin_parameters(
                            doc,
                            scope,
                            *device_index,
                            parameters,
                            db_str.as_deref(),
                        )
                    },
                )
            })
        }
        SetCommand::PluginsPreset {
            path,
            out,
            device_index,
            preset,
            selector,
        } => {
            let command = "set plugins preset";
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let preset_str = pystr::path_str(preset);
            let mut args = Map::new();
            args.insert("path".into(), json!(path_str));
            args.insert("out".into(), json!(out_str));
            args.insert("device_index".into(), json!(device_index));
            args.insert("preset".into(), json!(preset_str));
            selector.insert_args(&mut args, "");
            execute_command(runtime, command, Value::Object(args), || {
                write_set(
                    runtime,
                    command,
                    &path_str,
                    &out_str,
                    selector,
                    |doc, scope| load_plugin_preset(doc, scope, *device_index, &preset_str, None),
                )
            })
        }
        SetCommand::ModulatorMap {
            path,
            out,
            device_index,
            slot,
            target,
            selector,
            target_selector,
        } => {
            let command = "set modulator map";
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let mut args = Map::new();
            args.insert("path".into(), json!(path_str));
            args.insert("out".into(), json!(out_str));
            args.insert("device_index".into(), json!(device_index));
            args.insert("slot".into(), json!(slot));
            args.insert("target".into(), json!(target));
            selector.insert_args(&mut args, "");
            target_selector.insert_args(&mut args, "target_");
            execute_command(runtime, command, Value::Object(args), || {
                require_writable(runtime, command)?;
                let scope = selector.scope()?;
                let target_scope = target_scope(&scope, target_selector)?;
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let summary = map_lfo(
                    &mut doc,
                    &scope,
                    *device_index,
                    *slot,
                    &target_scope,
                    target,
                )?;
                save_live_set(&doc, &out_str)?;
                executed(merge_path_out(&path_str, &out_str, summary))
            })
        }
        SetCommand::AutomationWrite {
            path,
            out,
            target,
            points_json,
            track_index,
            track_name,
            return_track_index,
            main,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let args = json!({
                "path": path_str,
                "out": out_str,
                "target": target,
                "track_index": track_index,
                "track_name": track_name,
                "return_track_index": return_track_index,
                "main": main,
            });
            execute_command(runtime, "set automation write", args, || {
                require_writable(runtime, "set automation write")?;
                let scope = automation_scope(
                    *track_index,
                    track_name.as_deref(),
                    *return_track_index,
                    *main,
                )?;
                let points = parse_points_json(points_json)?;
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let summary = write_automation(&mut doc, &scope, target, &points)?;
                save_live_set(&doc, &out_str)?;
                executed(merge_path_out(&path_str, &out_str, summary))
            })
        }
        SetCommand::AutomationShape {
            path,
            out,
            target,
            shape,
            from_value,
            to_value,
            start,
            length,
            resolution,
            rate,
            curved,
            track_index,
            track_name,
            return_track_index,
            main,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let args = json!({
                "path": path_str,
                "out": out_str,
                "target": target,
                "shape": shape,
            });
            execute_command(runtime, "set automation shape", args, || {
                let scope = automation_scope(
                    *track_index,
                    track_name.as_deref(),
                    *return_track_index,
                    *main,
                )?;
                require_writable(runtime, "set automation shape")?;
                let points = if *curved {
                    generate_curved_shape_points(shape, *from_value, *to_value, *start, *length)?
                } else {
                    generate_shape_points(
                        shape,
                        *from_value,
                        *to_value,
                        *start,
                        *length,
                        *resolution,
                        *rate,
                    )?
                };
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let summary = write_automation(&mut doc, &scope, target, &points)?;
                save_live_set(&doc, &out_str)?;
                let mut result = Map::new();
                result.insert("path".into(), json!(path_str));
                result.insert("out".into(), json!(out_str));
                result.insert("shape".into(), json!(shape));
                for (k, v) in summary {
                    result.insert(k, v);
                }
                executed(result)
            })
        }
        SetCommand::LocatorsReplace {
            path,
            out,
            locators_json,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let args = json!({ "path": path_str, "out": out_str });
            execute_command(runtime, "set locators replace", args, || {
                require_writable(runtime, "set locators replace")?;
                let validated = parse_locators_json(locators_json)?;
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let summary = replace_locators(&mut doc, &validated)?;
                save_live_set(&doc, &out_str)?;
                executed(merge_path_out(&path_str, &out_str, summary))
            })
        }
        SetCommand::ClipReplaceAudio {
            path,
            out,
            audio_path,
            track_index,
            track_name,
            scene,
            start,
            clamp_markers,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let audio_str = pystr::path_str(audio_path);
            let args = json!({
                "path": path_str,
                "out": out_str,
                "audio_path": audio_str,
                "track_index": track_index,
                "track_name": track_name,
                "scene": scene,
                "start": start,
                "clamp_markers": clamp_markers,
            });
            execute_command(runtime, "set clip replace-audio", args, || {
                require_writable(runtime, "set clip replace-audio")?;
                if track_index.is_some() == track_name.is_some() {
                    return Err(AppError::invalid_argument(
                        "Pass exactly one of --track-index or --track-name",
                        "Use the track index or name from 'set inspect'.",
                    )
                    .into());
                }
                if scene.is_some() == start.is_some() {
                    return Err(AppError::invalid_argument(
                        "Pass exactly one of --scene or --start",
                        "Use --scene for a session clip or --start (beats) for an arrangement clip.",
                    )
                    .into());
                }
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let scope = AutomationScope::Track {
                    index: *track_index,
                    name: track_name.clone(),
                };
                let summary = replace_clip_audio(
                    &mut doc,
                    &scope,
                    *scene,
                    *start,
                    &audio_str,
                    &out_str,
                    *clamp_markers,
                )?;
                save_live_set(&doc, &out_str)?;
                executed(merge_path_out(&path_str, &out_str, summary))
            })
        }
        SetCommand::FollowAction {
            path,
            out,
            track_index,
            track_name,
            scene,
            start,
            action_a,
            action_b,
            chance_a,
            chance_b,
            time,
            linked,
            enabled,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let args = json!({
                "path": path_str,
                "out": out_str,
                "track_index": track_index,
                "track_name": track_name,
                "scene": scene,
                "start": start,
                "action_a": action_a,
                "action_b": action_b,
                "chance_a": chance_a,
                "chance_b": chance_b,
                "time": time,
                "linked": linked,
                "enabled": enabled,
            });
            execute_command(runtime, "set follow-action", args, || {
                require_writable(runtime, "set follow-action")?;
                if track_index.is_some() == track_name.is_some() {
                    return Err(AppError::invalid_argument(
                        "Pass exactly one of --track-index or --track-name",
                        "Use the track index or name from 'set inspect'.",
                    )
                    .into());
                }
                if scene.is_some() == start.is_some() {
                    return Err(AppError::invalid_argument(
                        "Pass exactly one of --scene or --start",
                        "Use --scene for a session clip or --start (beats) for an arrangement clip.",
                    )
                    .into());
                }
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let scope = AutomationScope::Track {
                    index: *track_index,
                    name: track_name.clone(),
                };
                let summary = write_follow_action(
                    &mut doc,
                    &scope,
                    *scene,
                    *start,
                    action_a.as_deref(),
                    action_b.as_deref(),
                    *chance_a,
                    *chance_b,
                    *time,
                    *linked,
                    *enabled,
                )?;
                save_live_set(&doc, &out_str)?;
                executed(merge_path_out(&path_str, &out_str, summary))
            })
        }
        SetCommand::GroupCreate {
            path,
            out,
            name,
            track_indices,
            color,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let args = json!({
                "path": path_str,
                "out": out_str,
                "name": name,
                "track_index": track_indices,
            });
            execute_command(runtime, "set group create", args, || {
                require_writable(runtime, "set group create")?;
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let summary = create_group(&mut doc, track_indices, name, *color)?;
                save_live_set(&doc, &out_str)?;
                executed(merge_path_out(&path_str, &out_str, summary))
            })
        }
        SetCommand::TempoSet {
            path,
            out,
            bpm,
            keep_seconds,
            anchor_beat,
            anchor_to,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = pystr::path_str(out);
            let args = json!({
                "path": path_str,
                "out": out_str,
                "bpm": bpm,
                "keep_seconds": keep_seconds,
                "anchor_beat": anchor_beat,
                "anchor_to": anchor_to,
            });
            execute_command(runtime, "set tempo set", args, || {
                require_writable(runtime, "set tempo set")?;
                if !keep_seconds && (anchor_beat.is_some() || anchor_to.is_some()) {
                    return Err(AppError::invalid_argument(
                        "--anchor-beat and --anchor-to need --keep-seconds",
                        "Add --keep-seconds, or drop the anchor options.",
                    )
                    .into());
                }
                require_new_output(&path_str, &out_str)?;
                let mut doc = load_live_set(&path_str)?;
                let summary = write_tempo(
                    &mut doc,
                    *bpm,
                    *keep_seconds,
                    anchor_beat.unwrap_or(0.0),
                    *anchor_to,
                )?;
                save_live_set(&doc, &out_str)?;
                executed(merge_path_out(&path_str, &out_str, summary))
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
    fn parse_covers_all_eleven_set_subcommands() {
        assert!(matches!(
            parse(&words("inspect --path Song.als")),
            Some(SetCommand::Inspect { .. })
        ));
        assert!(matches!(
            parse(&words("lint --path Song.als")),
            Some(SetCommand::Lint { .. })
        ));
        assert!(matches!(
            parse(&words("diff --from a.als --to b.als")),
            Some(SetCommand::Diff { .. })
        ));
        assert!(matches!(
            parse(&words("plugins list --format vst3 --include-disabled")),
            Some(SetCommand::PluginsList {
                include_disabled: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "automation write --path a.als --out b.als --main --target mixer.tempo --points-json []"
            )),
            Some(SetCommand::AutomationWrite { main: true, .. })
        ));
        assert!(matches!(
            parse(&words(
                "automation shape --path a.als --out b.als --track-index 0 --target mixer.volume --shape ramp --from 0 --to 1 --curved"
            )),
            Some(SetCommand::AutomationShape { curved: true, .. })
        ));
        assert!(matches!(
            parse(&words(
                "locators replace --path a.als --out b.als --locators-json []"
            )),
            Some(SetCommand::LocatorsReplace { .. })
        ));
        assert!(matches!(
            parse(&words(
                "clip replace-audio --path a.als --out b.als --track-index 0 --scene 0 --audio-path take.wav --clamp-markers"
            )),
            Some(SetCommand::ClipReplaceAudio {
                clamp_markers: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "follow-action --path a.als --out b.als --track-name Keys --scene 0 --action-a stop --linked --disabled"
            )),
            Some(SetCommand::FollowAction {
                linked: Some(true),
                enabled: Some(false),
                ..
            })
        ));
        assert!(matches!(
            parse(&words(
                "group create --path a.als --out b.als --name Drums --track-index 0 --track-index 1 --color -1"
            )),
            Some(SetCommand::GroupCreate { color: -1, .. })
        ));
        assert!(matches!(
            parse(&words(
                "tempo set --path a.als --out b.als --bpm 124 --keep-seconds --anchor-beat 64"
            )),
            Some(SetCommand::TempoSet {
                keep_seconds: true,
                ..
            })
        ));
    }

    #[test]
    fn parse_defers_usage_errors_and_help_to_python() {
        for line in [
            "",
            "inspect",
            "inspect --path a.als --help",
            "group create --path a.als --out b.als --name Drums",
            "group create --path a.als --out b.als --name Drums --track-index -1",
            "follow-action --path a.als --out b.als --track-index 0 --scene 0 --chance-a 120",
            "tempo set --path a.als --out b.als --bpm nan",
            "unknown --path a.als",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }

    #[test]
    fn parse_covers_plugin_and_modulator_commands() {
        assert!(matches!(
            parse(&words(
                "plugins params --path a.als --track-index 0 --device-index 1 --available --db x.db"
            )),
            Some(SetCommand::PluginsParams {
                device_index: 1,
                available: true,
                db: Some(_),
                ..
            })
        ));
        match parse(&words(
            "plugins configure --path a.als --out b.als --main --device-index 0 --parameter 45 --parameter Cutoff",
        )) {
            Some(SetCommand::PluginsConfigure {
                parameters,
                selector,
                ..
            }) => {
                assert_eq!(parameters, ["45", "Cutoff"]);
                assert!(selector.main);
            }
            _ => panic!("expected plugins configure"),
        }
        assert!(matches!(
            parse(&words(
                "plugins preset --path a.als --out b.als --return-track-index 0 --device-index 0 --preset p.fxp"
            )),
            Some(SetCommand::PluginsPreset { .. })
        ));
        match parse(&words(
            "modulator map --path a.als --out b.als --track-index 0 --device-index 0 --slot 8 --target device.0.param.45 --target-track-name Bass",
        )) {
            Some(SetCommand::ModulatorMap {
                slot,
                target,
                target_selector,
                ..
            }) => {
                assert_eq!((slot, target.as_str()), (8, "device.0.param.45"));
                assert_eq!(target_selector.track_name.as_deref(), Some("Bass"));
            }
            _ => panic!("expected modulator map"),
        }
        for line in [
            "plugins configure --path a.als --out b.als --track-index 0 --device-index 0",
            "plugins preset --path a.als --out b.als --track-index 0 --device-index 0 --preset p.fxp --db x.db",
            "modulator map --path a.als --out b.als --track-index 0 --device-index 0 --slot 9 --target mixer.pan",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }

    #[test]
    fn target_scope_defaults_to_the_device_track_and_allows_one_selector() {
        let scope = AutomationScope::Track {
            index: Some(0),
            name: None,
        };
        let none = TrackSelector::default();
        assert!(matches!(
            target_scope(&scope, &none),
            Ok(AutomationScope::Track { index: Some(0), .. })
        ));
        let main = TrackSelector {
            main: true,
            ..TrackSelector::default()
        };
        assert!(matches!(
            target_scope(&scope, &main),
            Ok(AutomationScope::Main)
        ));
        let returns = TrackSelector {
            return_track_index: Some(1),
            ..TrackSelector::default()
        };
        assert!(matches!(
            target_scope(&scope, &returns),
            Ok(AutomationScope::Return { index: 1 })
        ));
        let both = TrackSelector {
            track_index: Some(1),
            main: true,
            ..TrackSelector::default()
        };
        match target_scope(&scope, &both) {
            Err(Stop::Error(error)) => {
                assert_eq!(error.message, "Pass at most one target track selector")
            }
            _ => panic!("expected INVALID_ARGUMENT"),
        }
    }
}
