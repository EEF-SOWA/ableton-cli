//! CLI parsing and dispatch for `audio transient analyze`, `audio groove extract`,
//! `audio render`, and `clip cut-to-drum-rack`.

use std::fs;
use std::process::ExitCode;

use serde_json::{Value, json};

use crate::commands::Executed;
use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;
use crate::remote::{executed, parse_int_arg, parse_signed_float_arg};
use crate::runtime::{Runtime, execute_command};

use super::cut_to_drum_rack::{self, CutToDrumRackCmd};
use super::groove::{BEATS_PER_BAR, extract_groove};
use super::synthesis::{load_audio_spec, render_audio_spec};
use super::transient::analyze_transients;

pub enum AudioEngineCmd {
    TransientAnalyze {
        path: String,
        bpm: f64,
        max_slices: i64,
    },
    GrooveExtract {
        path: String,
        bpm: f64,
        grid: String,
        bars: Option<i64>,
        max_slices: i64,
        out: Option<String>,
    },
    Render {
        spec: String,
        out: String,
        seed: Option<i64>,
    },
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
        Some(value) => Some(value),
        None => iter.next().map(String::as_str),
    }
}

pub fn parse(args: &[String]) -> Option<AudioEngineCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "transient" => {
            let (action, opt_args) = rest.split_first()?;
            if action != "analyze" {
                return None;
            }
            parse_transient_analyze(opt_args)
        }
        "groove" => {
            let (action, opt_args) = rest.split_first()?;
            if action != "extract" {
                return None;
            }
            parse_groove_extract(opt_args)
        }
        "render" => parse_render(rest),
        _ => None,
    }
}

fn parse_transient_analyze(args: &[String]) -> Option<AudioEngineCmd> {
    let mut path: Option<String> = None;
    let mut bpm: Option<f64> = None;
    let mut max_slices: Option<i64> = None;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--bpm" if bpm.is_none() => {
                bpm = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--max-slices" if max_slices.is_none() => {
                max_slices = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            _ => return None,
        }
    }

    Some(AudioEngineCmd::TransientAnalyze {
        path: path?,
        bpm: bpm?,
        max_slices: max_slices.unwrap_or(32),
    })
}

fn parse_groove_extract(args: &[String]) -> Option<AudioEngineCmd> {
    let mut path: Option<String> = None;
    let mut bpm: Option<f64> = None;
    let mut grid: Option<String> = None;
    let mut bars: Option<i64> = None;
    let mut max_slices: Option<i64> = None;
    let mut out: Option<String> = None;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--path" if path.is_none() => path = Some(take_val(inline, &mut iter)?.to_string()),
            "--bpm" if bpm.is_none() => {
                bpm = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--grid" if grid.is_none() => grid = Some(take_val(inline, &mut iter)?.to_string()),
            "--bars" if bars.is_none() => {
                bars = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--max-slices" if max_slices.is_none() => {
                max_slices = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            _ => return None,
        }
    }

    Some(AudioEngineCmd::GrooveExtract {
        path: path?,
        bpm: bpm?,
        grid: grid.unwrap_or_else(|| "1/16".to_string()),
        bars,
        max_slices: max_slices.unwrap_or(256),
        out,
    })
}

fn parse_render(args: &[String]) -> Option<AudioEngineCmd> {
    let mut spec: Option<String> = None;
    let mut out: Option<String> = None;
    let mut seed: Option<i64> = None;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--spec" if spec.is_none() => spec = Some(take_val(inline, &mut iter)?.to_string()),
            "--out" if out.is_none() => out = Some(take_val(inline, &mut iter)?.to_string()),
            "--seed" if seed.is_none() => {
                seed = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            _ => return None,
        }
    }

    Some(AudioEngineCmd::Render {
        spec: spec?,
        out: out?,
        seed,
    })
}

pub fn execute(command: &AudioEngineCmd, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        AudioEngineCmd::TransientAnalyze {
            path,
            bpm,
            max_slices,
        } => {
            let path_str = pystr::path_str(path);
            let args = json!({ "path": path_str, "bpm": bpm, "max_slices": max_slices });
            execute_command(runtime, "audio transient analyze", args, || {
                executed(analyze_transients(&path_str, *bpm, *max_slices)?)
            })
        }
        AudioEngineCmd::GrooveExtract {
            path,
            bpm,
            grid,
            bars,
            max_slices,
            out,
        } => {
            let path_str = pystr::path_str(path);
            let out_str = out.as_deref().map(pystr::path_str);
            let args = json!({
                "path": path_str,
                "bpm": bpm,
                "grid": grid,
                "bars": bars,
                "max_slices": max_slices,
                "out": out_str,
            });
            execute_command(runtime, "audio groove extract", args, || {
                let analysis = analyze_transients(&path_str, *bpm, *max_slices)?;
                let onsets = analysis
                    .get("onset_points_beats")
                    .and_then(Value::as_array)
                    .ok_or_else(crate::remote::internal_error)?;
                let strengths = analysis
                    .get("onset_strengths")
                    .and_then(Value::as_array)
                    .ok_or_else(crate::remote::internal_error)?;
                let mut transients = Vec::with_capacity(onsets.len());
                for (pos, strength) in onsets.iter().zip(strengths.iter()) {
                    let p = pos.as_f64().ok_or_else(crate::remote::internal_error)?;
                    let s = strength
                        .as_f64()
                        .ok_or_else(crate::remote::internal_error)?;
                    if let Some(bar_limit) = bars {
                        let max_beat = *bar_limit as f64 * BEATS_PER_BAR;
                        if p >= max_beat {
                            continue;
                        }
                    }
                    transients.push((p, s));
                }
                let profile =
                    extract_groove(&transients, grid, BEATS_PER_BAR, 6).map_err(|msg| {
                        Stop::Error(Box::new(AppError::invalid_argument(
                            msg,
                            "Use a grid that divides the bar, e.g. --grid 1/16.",
                        )))
                    })?;
                if let Some(ref dest) = out_str {
                    let serialized = format!(
                        "{}\n",
                        output::dumps_indented(&Value::Object(profile.clone()))
                    );
                    fs::write(dest, serialized).map_err(|_| crate::remote::internal_error())?;
                }
                Ok(Executed {
                    result: profile,
                    human: None,
                })
            })
        }
        AudioEngineCmd::Render { spec, out, seed } => {
            let spec_str = pystr::path_str(spec);
            let out_str = pystr::path_str(out);
            let args = json!({ "spec": spec_str, "out": out_str, "seed": seed });
            execute_command(runtime, "audio render", args, || {
                let loaded = load_audio_spec(&spec_str)?;
                executed(render_audio_spec(&loaded, &out_str, *seed)?)
            })
        }
    }
}

pub fn parse_cut_to_drum_rack(args: &[String]) -> Option<CutToDrumRackCmd> {
    let mut source_track: Option<i64> = None;
    let mut source_clip: Option<i64> = None;
    let mut source: Option<String> = None;
    let mut source_file: Option<String> = None;
    let mut target_track: Option<i64> = None;
    let mut grid: Option<String> = None;
    let mut slice_count: Option<i64> = None;
    let mut transient = false;
    let mut bpm: Option<f64> = None;
    let mut max_slices: Option<i64> = None;
    let mut start_pad: Option<i64> = None;
    let mut create_trigger_clip = false;
    let mut trigger_clip_slot: Option<i64> = None;

    let mut iter = args.iter();
    while let Some(token) = iter.next() {
        let (name, inline) = split_option(token);
        match name {
            "--source-track" if source_track.is_none() => {
                source_track = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--source-clip" if source_clip.is_none() => {
                source_clip = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--source" if source.is_none() => {
                source = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--source-file" if source_file.is_none() => {
                source_file = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--target-track" if target_track.is_none() => {
                target_track = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--grid" if grid.is_none() => {
                grid = Some(take_val(inline, &mut iter)?.to_string());
            }
            "--slice-count" if slice_count.is_none() => {
                slice_count = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--transient" if inline.is_none() && !transient => transient = true,
            "--bpm" if bpm.is_none() => {
                bpm = Some(parse_signed_float_arg(take_val(inline, &mut iter)?)?);
            }
            "--max-slices" if max_slices.is_none() => {
                max_slices = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--start-pad" if start_pad.is_none() => {
                start_pad = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            "--create-trigger-clip" if inline.is_none() && !create_trigger_clip => {
                create_trigger_clip = true;
            }
            "--trigger-clip-slot" if trigger_clip_slot.is_none() => {
                trigger_clip_slot = Some(parse_int_arg(take_val(inline, &mut iter)?, true)?);
            }
            _ => return None,
        }
    }

    Some(CutToDrumRackCmd {
        source_track,
        source_clip,
        source,
        source_file,
        target_track,
        grid,
        slice_count,
        transient,
        bpm,
        max_slices: max_slices.unwrap_or(32),
        start_pad: start_pad.unwrap_or(0),
        create_trigger_clip,
        trigger_clip_slot,
    })
}

pub fn execute_cut_to_drum_rack(cmd: &CutToDrumRackCmd, runtime: &Runtime) -> Option<ExitCode> {
    let source_file_str = cmd.source_file.as_deref().map(pystr::path_str);
    let args = json!({
        "source_track": cmd.source_track,
        "source_clip": cmd.source_clip,
        "source": cmd.source,
        "source_file": source_file_str,
        "target_track": cmd.target_track,
        "grid": cmd.grid,
        "slice_count": cmd.slice_count,
        "transient": cmd.transient,
        "bpm": cmd.bpm,
        "max_slices": cmd.max_slices,
        "start_pad": cmd.start_pad,
        "create_trigger_clip": cmd.create_trigger_clip,
        "trigger_clip_slot": cmd.trigger_clip_slot,
    });
    execute_command(runtime, "clip cut-to-drum-rack", args, || {
        let client = runtime.client()?;
        executed(cut_to_drum_rack::run(cmd, client)?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parses_supported_audio_commands_and_defers_others() {
        assert!(matches!(
            parse(&words("transient analyze --path a.wav --bpm 120 --max-slices 8")),
            Some(AudioEngineCmd::TransientAnalyze {
                bpm,
                max_slices: 8,
                ..
            }) if bpm == 120.0
        ));
        assert!(matches!(
            parse(&words(
                "groove extract --path a.wav --bpm 120 --grid 1/8T --bars 2 --out g.json"
            )),
            Some(AudioEngineCmd::GrooveExtract {
                bars: Some(2),
                max_slices: 256,
                out: Some(_),
                ..
            })
        ));
        assert!(matches!(
            parse(&words("render --spec s.toml --out w.wav --seed 42")),
            Some(AudioEngineCmd::Render { seed: Some(42), .. })
        ));

        for line in [
            "",
            "transient analyze --help",
            "transient analyze --path a.wav",
            "transients --path a.wav --bpm 120",
            "stems split --project p.json",
            "asset list --project p.json",
            "render --spec s.toml",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }

    #[test]
    fn parses_cut_to_drum_rack_and_defers_help_or_unknown() {
        assert!(parse_cut_to_drum_rack(&words(
            "--source-track 1 --source-clip 0 --slice-count 8 --create-trigger-clip --trigger-clip-slot 1"
        ))
        .is_some());
        assert!(
            parse_cut_to_drum_rack(&words(
                "--source-file ./loops/drum.wav --transient --bpm 174 --max-slices 16"
            ))
            .is_some()
        );
        assert!(parse_cut_to_drum_rack(&words("--help")).is_none());
        assert!(parse_cut_to_drum_rack(&words("--unknown 1")).is_none());
        assert!(parse_cut_to_drum_rack(&words("positional")).is_none());
    }
}
