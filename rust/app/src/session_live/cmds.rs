//! CLI parsing and dispatch for `session capture`, `session capture-tracks`,
//! `session capture-direct`, `session capture-mix`, `session watch`, and `session events`.

use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::interrupt;
use crate::output::{self, OutputMode};
use crate::pystr;
use crate::remote::{executed, parse_int_arg, parse_signed_float_arg, require_non_negative};
use crate::runtime::{Runtime, execute_command};

use super::capture::{
    capture_direct, capture_mix, capture_session, capture_tracks, is_interrupted_cleanup_error,
};
use super::events::{EventStream, KNOWN_EVENTS, validate_events};
use super::watch::{WATCH_SCOPES, run_watch_loop, validate_watch_interval, validate_watch_scope};

const TRACK_INDEX_HINT: &str = "Use a valid track index from 'ableton-cli tracks list'.";

pub enum SessionLiveCmd {
    Capture {
        track_index: i64,
        slot: i64,
        bars: f64,
        start: f64,
        set_routing: bool,
        qa_project: Option<String>,
    },
    CaptureTracks {
        start: f64,
        track_indexes: Vec<i64>,
        bars: f64,
        bypass_main_devices: bool,
    },
    CaptureDirect {
        track_index: i64,
        start: f64,
        bars: f64,
        tap: String,
    },
    CaptureMix {
        start: f64,
        bars: f64,
        bypass_main_devices: bool,
    },
    Watch {
        interval_ms: i64,
        scope: String,
        count: Option<i64>,
        include_position: bool,
    },
    Events {
        events: Option<String>,
        count: Option<i64>,
        idle_timeout_ms: Option<i64>,
    },
}

fn split_option(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

struct OptParser<'a> {
    iter: std::slice::Iter<'a, String>,
}

impl<'a> OptParser<'a> {
    fn new(args: &'a [String]) -> Self {
        Self { iter: args.iter() }
    }

    fn next_token(&mut self) -> Option<(&'a str, Option<&'a str>)> {
        self.iter.next().map(|tok| split_option(tok))
    }

    fn take_val(&mut self, inline: Option<&'a str>) -> Option<&'a str> {
        match inline {
            Some(v) => Some(v),
            None => self.iter.next().map(String::as_str),
        }
    }
}

fn set_str(slot: &mut Option<String>, val: &str) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(val.to_string());
    Some(())
}

fn set_flag(slot: &mut bool, inline: Option<&str>) -> Option<()> {
    if inline.is_some() || *slot {
        return None;
    }
    *slot = true;
    Some(())
}

fn set_paired_flag(slot: &mut Option<bool>, value: bool, inline: Option<&str>) -> Option<()> {
    if inline.is_some() || slot.is_some() {
        return None;
    }
    *slot = Some(value);
    Some(())
}

fn set_float(slot: &mut Option<f64>, val: &str) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(parse_signed_float_arg(val)?);
    Some(())
}

fn set_int(slot: &mut Option<i64>, val: &str) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(parse_int_arg(val, true)?);
    Some(())
}

pub fn parse(args: &[String]) -> Option<SessionLiveCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "capture" => parse_capture(rest),
        "capture-tracks" => parse_capture_tracks(rest),
        "capture-direct" => parse_capture_direct(rest),
        "capture-mix" => parse_capture_mix(rest),
        "watch" => parse_watch(rest),
        "events" => parse_events(rest),
        _ => None,
    }
}

fn parse_capture(args: &[String]) -> Option<SessionLiveCmd> {
    let (mut track_index, mut slot, mut bars, mut start) = (None, None, None, None);
    let mut set_routing = false;
    let mut qa_project = None;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--track-index" => {
                let v = p.take_val(inline)?;
                set_int(&mut track_index, v)?;
            }
            "--slot" => {
                let v = p.take_val(inline)?;
                set_int(&mut slot, v)?;
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_float(&mut bars, v)?;
            }
            "--start" => {
                let v = p.take_val(inline)?;
                set_float(&mut start, v)?;
            }
            "--set-routing" => set_flag(&mut set_routing, inline)?,
            "--qa-project" => {
                let v = p.take_val(inline)?;
                set_str(&mut qa_project, v)?;
            }
            _ => return None,
        }
    }
    Some(SessionLiveCmd::Capture {
        track_index: track_index?,
        slot: slot?,
        bars: bars?,
        start: start?,
        set_routing,
        qa_project,
    })
}

fn parse_capture_tracks(args: &[String]) -> Option<SessionLiveCmd> {
    let mut start = None;
    let mut track_indexes = Vec::new();
    let mut bars = None;
    let mut bypass_main_devices = false;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--start" => {
                let v = p.take_val(inline)?;
                set_float(&mut start, v)?;
            }
            "--track-index" => {
                let v = p.take_val(inline)?;
                track_indexes.push(parse_int_arg(v, true)?);
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_float(&mut bars, v)?;
            }
            "--bypass-main-devices" => set_flag(&mut bypass_main_devices, inline)?,
            _ => return None,
        }
    }
    Some(SessionLiveCmd::CaptureTracks {
        start: start?,
        track_indexes,
        bars: bars.unwrap_or(8.0),
        bypass_main_devices,
    })
}

fn parse_capture_direct(args: &[String]) -> Option<SessionLiveCmd> {
    let (mut track_index, mut start, mut bars, mut tap) = (None, None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--track-index" => {
                let v = p.take_val(inline)?;
                set_int(&mut track_index, v)?;
            }
            "--start" => {
                let v = p.take_val(inline)?;
                set_float(&mut start, v)?;
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_float(&mut bars, v)?;
            }
            "--tap" => {
                let v = p.take_val(inline)?;
                set_str(&mut tap, v)?;
            }
            _ => return None,
        }
    }
    Some(SessionLiveCmd::CaptureDirect {
        track_index: track_index?,
        start: start?,
        bars: bars?,
        tap: tap.unwrap_or_else(|| "post-fx".to_string()),
    })
}

fn parse_capture_mix(args: &[String]) -> Option<SessionLiveCmd> {
    let (mut start, mut bars) = (None, None);
    let mut bypass_main_devices = false;
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--start" => {
                let v = p.take_val(inline)?;
                set_float(&mut start, v)?;
            }
            "--bars" => {
                let v = p.take_val(inline)?;
                set_float(&mut bars, v)?;
            }
            "--bypass-main-devices" => set_flag(&mut bypass_main_devices, inline)?,
            _ => return None,
        }
    }
    Some(SessionLiveCmd::CaptureMix {
        start: start?,
        bars: bars.unwrap_or(8.0),
        bypass_main_devices,
    })
}

fn parse_watch(args: &[String]) -> Option<SessionLiveCmd> {
    let (mut interval_ms, mut scope, mut count, mut include_position) = (None, None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--interval-ms" => {
                let v = p.take_val(inline)?;
                set_int(&mut interval_ms, v)?;
            }
            "--scope" => {
                let v = p.take_val(inline)?;
                set_str(&mut scope, v)?;
            }
            "--count" => {
                let v = p.take_val(inline)?;
                set_int(&mut count, v)?;
            }
            "--include-position" => set_paired_flag(&mut include_position, true, inline)?,
            "--no-include-position" => set_paired_flag(&mut include_position, false, inline)?,
            _ => return None,
        }
    }
    Some(SessionLiveCmd::Watch {
        interval_ms: interval_ms.unwrap_or(500),
        scope: scope.unwrap_or_else(|| "all".to_string()),
        count,
        include_position: include_position.unwrap_or(false),
    })
}

fn parse_events(args: &[String]) -> Option<SessionLiveCmd> {
    let (mut events, mut count, mut idle_timeout_ms) = (None, None, None);
    let mut p = OptParser::new(args);
    while let Some((name, inline)) = p.next_token() {
        match name {
            "--events" => {
                let v = p.take_val(inline)?;
                set_str(&mut events, v)?;
            }
            "--count" => {
                let v = p.take_val(inline)?;
                set_int(&mut count, v)?;
            }
            "--idle-timeout-ms" => {
                let v = p.take_val(inline)?;
                set_int(&mut idle_timeout_ms, v)?;
            }
            _ => return None,
        }
    }
    if idle_timeout_ms.is_some_and(|ms| ms <= 0) {
        return None;
    }
    Some(SessionLiveCmd::Events {
        events,
        count,
        idle_timeout_ms,
    })
}

fn require_positive_float(name: &str, value: f64, hint: &str) -> Result<f64, Stop> {
    if !value.is_finite() {
        return Err(AppError::invalid_argument(
            format!("{name} must be finite, got {value}"),
            hint,
        )
        .into());
    }
    if value <= 0.0 {
        return Err(AppError::invalid_argument(
            format!("{name} must be > 0, got {}", pystr::format_py_float(value)),
            hint,
        )
        .into());
    }
    Ok(value)
}

fn require_non_negative_float(name: &str, value: f64, hint: &str) -> Result<f64, Stop> {
    if !value.is_finite() {
        return Err(AppError::invalid_argument(
            format!("{name} must be finite, got {value}"),
            hint,
        )
        .into());
    }
    if value < 0.0 {
        return Err(AppError::invalid_argument(
            format!("{name} must be >= 0, got {}", pystr::format_py_float(value)),
            hint,
        )
        .into());
    }
    Ok(value)
}

fn emit_app_error(runtime: &Runtime, command: &str, args: Value, error: &AppError) -> ExitCode {
    match runtime.output {
        OutputMode::Json => output::emit_json(&output::error_payload(command, args, error)),
        OutputMode::Human => output::emit_human_error(error),
    }
    ExitCode::from(error.exit_code as u8)
}

pub fn execute(command: &SessionLiveCmd, runtime: &Runtime) -> Option<ExitCode> {
    match command {
        SessionLiveCmd::Watch { .. } | SessionLiveCmd::Events { .. } => {
            interrupt::exit_success_on_interrupt()
        }
        _ => interrupt::record_on_interrupt(),
    }
    let code = match command {
        SessionLiveCmd::Capture {
            track_index,
            slot,
            bars,
            start,
            set_routing,
            qa_project,
        } => {
            let args = json!({
                "track_index": track_index,
                "slot": slot,
                "bars": bars,
                "start": start,
                "set_routing": set_routing,
                "qa_project": qa_project,
            });
            execute_command(runtime, "session capture", args, || {
                let valid_track = require_non_negative("track", *track_index, TRACK_INDEX_HINT)?;
                let valid_slot =
                    require_non_negative("track", *slot, "Use a valid clip slot index.")?;
                let valid_bars =
                    require_positive_float("bars", *bars, "Use a positive --bars value.")?;
                let valid_start = require_non_negative_float(
                    "start",
                    *start,
                    "Use a non-negative --start value in beats.",
                )?;
                let mut client = runtime.client()?;
                let captured = capture_session(
                    &mut client,
                    valid_track,
                    valid_slot,
                    valid_bars,
                    valid_start,
                    *set_routing,
                    qa_project.as_deref(),
                );
                exit_unless_cleanup_failed(&captured);
                executed(captured?)
            })
        }
        SessionLiveCmd::CaptureTracks {
            start,
            track_indexes,
            bars,
            bypass_main_devices,
        } => {
            let args = json!({
                "track_indexes": track_indexes,
                "bars": bars,
                "start": start,
                "bypass_main_devices": bypass_main_devices,
            });
            execute_command(runtime, "session capture-tracks", args, || {
                if runtime.read_only {
                    return Err(AppError::read_only_violation("session capture-tracks").into());
                }
                let mut valid_tracks = Vec::with_capacity(track_indexes.len());
                for &track in track_indexes {
                    valid_tracks.push(require_non_negative("track", track, TRACK_INDEX_HINT)?);
                }
                let valid_bars =
                    require_positive_float("bars", *bars, "Use a positive --bars value.")?;
                let valid_start = require_non_negative_float(
                    "start",
                    *start,
                    "Use a non-negative --start value in beats.",
                )?;
                let mut client = runtime.client()?;
                let captured = capture_tracks(
                    &mut client,
                    &valid_tracks,
                    valid_bars,
                    valid_start,
                    *bypass_main_devices,
                );
                exit_unless_cleanup_failed(&captured);
                executed(captured?)
            })
        }
        SessionLiveCmd::CaptureDirect {
            track_index,
            start,
            bars,
            tap,
        } => {
            let args = json!({
                "track_index": track_index,
                "tap": tap,
                "start": start,
                "bars": bars,
            });
            execute_command(runtime, "session capture-direct", args, || {
                if runtime.read_only {
                    return Err(AppError::read_only_violation("session capture-direct").into());
                }
                let valid_track = require_non_negative("track", *track_index, TRACK_INDEX_HINT)?;
                let valid_bars =
                    require_positive_float("bars", *bars, "Use a positive --bars value.")?;
                let valid_start = require_non_negative_float(
                    "start",
                    *start,
                    "Use a non-negative --start value in beats.",
                )?;
                let mut client = runtime.client()?;
                let captured =
                    capture_direct(&mut client, valid_track, tap, valid_bars, valid_start);
                exit_unless_cleanup_failed(&captured);
                executed(captured?)
            })
        }
        SessionLiveCmd::CaptureMix {
            start,
            bars,
            bypass_main_devices,
        } => {
            let args = json!({
                "bars": bars,
                "start": start,
                "bypass_main_devices": bypass_main_devices,
            });
            execute_command(runtime, "session capture-mix", args, || {
                if runtime.read_only {
                    return Err(AppError::read_only_violation("session capture-mix").into());
                }
                let valid_bars =
                    require_positive_float("bars", *bars, "Use a positive --bars value.")?;
                let valid_start = require_non_negative_float(
                    "start",
                    *start,
                    "Use a non-negative --start value in beats.",
                )?;
                let mut client = runtime.client()?;
                let captured =
                    capture_mix(&mut client, valid_bars, valid_start, *bypass_main_devices);
                exit_unless_cleanup_failed(&captured);
                executed(captured?)
            })
        }
        SessionLiveCmd::Watch {
            interval_ms,
            scope,
            count,
            include_position,
        } => {
            let args = json!({
                "interval_ms": interval_ms,
                "scope": scope,
                "count": count,
                "include_position": include_position,
            });
            if *interval_ms < 50 || !WATCH_SCOPES.contains(&scope.as_str()) {
                return execute_command(runtime, "session watch", args, || {
                    validate_watch_interval(*interval_ms)?;
                    validate_watch_scope(scope)?;
                    executed(Map::new())
                });
            }
            if runtime.plan
                || runtime.dry_run
                || (runtime.require_confirmation && !runtime.confirm_destructive)
            {
                return execute_command(runtime, "session watch", args, || executed(Map::new()));
            }
            let mut client = match runtime.client() {
                Ok(c) => c,
                Err(err) => return Some(emit_app_error(runtime, "session watch", args, &err)),
            };
            match run_watch_loop(&mut client, scope, *interval_ms, *count, *include_position) {
                Ok(()) => Some(ExitCode::SUCCESS),
                Err(Stop::Error(err)) => Some(emit_app_error(runtime, "session watch", args, &err)),
                Err(Stop::Fallback) => None,
            }
        }
        SessionLiveCmd::Events {
            events,
            count,
            idle_timeout_ms,
        } => {
            let args = json!({
                "events": events,
                "count": count,
                "idle_timeout_ms": idle_timeout_ms,
            });
            if runtime.plan
                || runtime.dry_run
                || (runtime.require_confirmation && !runtime.confirm_destructive)
            {
                return execute_command(runtime, "session events", args, || {
                    validate_events(events.as_deref())?;
                    executed(Map::new())
                });
            }
            if let Some(raw) = events.as_deref()
                && raw.split(',').any(|item| {
                    let s = pystr::strip(item);
                    !s.is_empty() && !KNOWN_EVENTS.contains(&s)
                })
            {
                return execute_command(runtime, "session events", args, || {
                    validate_events(events.as_deref())?;
                    executed(Map::new())
                });
            }

            let selected = match validate_events(events.as_deref()) {
                Ok(list) => list,
                Err(Stop::Error(err)) => {
                    return Some(emit_app_error(runtime, "session events", args, &err));
                }
                Err(Stop::Fallback) => return None,
            };
            let mut stream = match EventStream::new(&runtime.settings, selected, *idle_timeout_ms) {
                Ok(s) => s,
                Err(Stop::Error(err)) => {
                    return Some(emit_app_error(runtime, "session events", args, &err));
                }
                Err(Stop::Fallback) => return None,
            };
            if let Err(err) = stream.open() {
                stream.close();
                return Some(emit_app_error(runtime, "session events", args, &err));
            }
            let stream_res =
                stream.stream(*count, |ev| crate::output::outln!("{}", output::dumps(ev)));
            stream.close();
            match stream_res {
                Ok(()) => Some(ExitCode::SUCCESS),
                Err(err) => Some(emit_app_error(runtime, "session events", args, &err)),
            }
        }
    };
    // A cleanup failure after Ctrl-C was reported above; the command still ends as interrupted.
    interrupt::exit_if_interrupted();
    code
}

/// After Ctrl-C, exit 130 silently unless a cleanup step failed and must be reported first.
fn exit_unless_cleanup_failed<T>(captured: &Result<T, Stop>) {
    if !is_interrupted_cleanup_error(captured) {
        interrupt::exit_if_interrupted();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_all_six_session_live_subcommands() {
        assert!(matches!(
            parse(&words(
                "capture --track-index 0 --slot 0 --bars 8 --start 32 --set-routing --qa-project ./p.json"
            )),
            Some(SessionLiveCmd::Capture {
                track_index: 0,
                slot: 0,
                bars: 8.0,
                start: 32.0,
                set_routing: true,
                qa_project: Some(_),
            })
        ));
        assert!(matches!(
            parse(&words(
                "capture-tracks --track-index 0 --track-index 3 --start 304 --bars 8 --bypass-main-devices"
            )),
            Some(SessionLiveCmd::CaptureTracks {
                start: 304.0,
                track_indexes,
                bars: 8.0,
                bypass_main_devices: true,
            }) if track_indexes == vec![0, 3]
        ));
        assert!(matches!(
            parse(&words(
                "capture-direct --track-index 3 --tap post-fx --start 96 --bars 8"
            )),
            Some(SessionLiveCmd::CaptureDirect {
                track_index: 3,
                start: 96.0,
                bars: 8.0,
                tap,
            }) if tap == "post-fx"
        ));
        assert!(matches!(
            parse(&words(
                "capture-mix --start 4 --bars 8 --bypass-main-devices"
            )),
            Some(SessionLiveCmd::CaptureMix {
                start: 4.0,
                bars: 8.0,
                bypass_main_devices: true,
            })
        ));
        assert!(matches!(
            parse(&words(
                "watch --interval-ms 500 --scope all --count 5 --include-position"
            )),
            Some(SessionLiveCmd::Watch {
                interval_ms: 500,
                scope,
                count: Some(5),
                include_position: true,
            }) if scope == "all"
        ));
        assert!(matches!(
            parse(&words(
                "events --events tempo,is_playing --count 5 --idle-timeout-ms 5000"
            )),
            Some(SessionLiveCmd::Events {
                events: Some(_),
                count: Some(5),
                idle_timeout_ms: Some(5000),
            })
        ));
    }

    #[test]
    fn parse_declines_missing_required_unknown_flags_and_help() {
        for line in [
            "",
            "capture --track-index 0 --slot 0 --bars 8",
            "capture --help",
            "capture-tracks --bars 8",
            "capture-direct --track-index 0 --start 4",
            "capture-mix",
            "watch --max-duration-ms 1000",
            "watch --include-position --no-include-position",
            "watch extra",
            "events --idle-timeout-ms 0",
            "events --idle-timeout-ms -100",
            "events --bogus",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
