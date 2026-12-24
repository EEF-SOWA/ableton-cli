//! Restart Ableton Live cleanly (quit -> grace period -> force-kill -> relaunch),
//! mirroring `src/ableton_cli/live_restart.py`.

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::macos;
use crate::liveset::model::format_py_g;
use crate::output;
use crate::pystr;

pub const DEFAULT_APP: &str = "Ableton Live 12 Suite";
pub const DEFAULT_GRACE_SECONDS: f64 = 10.0;

pub fn app_pids(app: &str, ps_output: &str) -> Vec<i64> {
    let marker = format!("/{app}.app/Contents/MacOS/");
    let mut pids = Vec::new();
    for line in ps_output.lines() {
        let trimmed = line.trim();
        let (pid, comm) = match trimmed.split_once(' ') {
            Some(pair) => pair,
            None => (trimmed, ""),
        };
        if !pid.is_empty()
            && pid.bytes().all(|b| b.is_ascii_digit())
            && comm.contains(&marker)
            && let Ok(num) = pid.parse::<i64>()
        {
            pids.push(num);
        }
    }
    pids
}

pub fn is_running(app: &str) -> Result<bool, Stop> {
    Ok(!pgrep(app)?.is_empty())
}

pub fn launch_args(app: &str, path: Option<&str>, headless: bool) -> Vec<String> {
    let mut args = if headless {
        vec!["-g", "-j", "-a", app]
    } else {
        vec!["-a", app]
    }
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();
    if let Some(p) = path {
        args.push(p.to_string());
    }
    args
}

pub fn launch_live(app: &str, path: Option<&str>, headless: bool) -> Result<(), AppError> {
    let args = launch_args(app, path, headless);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_checked_app_error("open", &refs)
}

fn pgrep(app: &str) -> Result<Vec<i64>, Stop> {
    let out = macos::run_command_timeout("ps", &["-axo", "pid=,comm="], Duration::from_secs(10))
        .map_err(|_| Stop::Fallback)?;
    Ok(app_pids(app, &out.stdout))
}

fn run_checked_app_error(program: &str, args: &[&str]) -> Result<(), AppError> {
    match macos::run_command_timeout(program, args, Duration::from_secs(15)) {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let detail = macos::format_non_zero_exit(program, args, out.status);
            Err(AppError::with_code(
                "INTERNAL_ERROR",
                format!("command {} failed: {detail}", pystr::repr_str(program)),
                Some("Check that Live is installed and the app name matches --app.".to_string()),
                ExitCode::ExecutionFailed,
                None,
            ))
        }
        Err(err) => {
            let detail = macos::format_subprocess_error(program, args, &err);
            Err(AppError::with_code(
                "INTERNAL_ERROR",
                format!("command {} failed: {detail}", pystr::repr_str(program)),
                Some("Check that Live is installed and the app name matches --app.".to_string()),
                ExitCode::ExecutionFailed,
                None,
            ))
        }
    }
}

fn quit_app(app: &str) -> Result<(), Stop> {
    if pgrep(app)?.is_empty() {
        return Ok(());
    }
    let args = [
        "-e",
        "on run argv",
        "-e",
        "tell application (item 1 of argv) to quit",
        "-e",
        "end run",
        app,
    ];
    // Timeout or non-zero exit means Live ignored the quit (e.g. blocked on a dialog).
    let _ = run_checked_app_error("osascript", &args);
    Ok(())
}

fn force_kill_refused(grace_seconds: f64, pids: &[i64]) -> AppError {
    let grace = format_py_g(grace_seconds).unwrap_or_else(|_| grace_seconds.to_string());
    AppError::with_code(
        "TIMEOUT",
        format!(
            "Live is still running {grace}s after the quit request; it was not \
             force-killed because that loses unsaved work"
        ),
        Some(
            "Answer any dialog in Live and let it quit, then retry. To force it, pass \
             --unsaved discard --yes."
                .to_string(),
        ),
        ExitCode::Timeout,
        Some(output::object(json!({ "pids": pids }))),
    )
}

#[allow(clippy::too_many_arguments)]
fn restart_live_with(
    app: &str,
    grace_seconds: f64,
    allow_force_kill: bool,
    mut pgrep_fn: impl FnMut(&str) -> Result<Vec<i64>, Stop>,
    mut quit_fn: impl FnMut(&str) -> Result<(), Stop>,
    mut kill_fn: impl FnMut(i64) -> Result<(), Stop>,
    mut launch_fn: impl FnMut(&str, Option<&str>, bool) -> Result<(), Stop>,
    mut sleep_fn: impl FnMut(Duration),
    mut quit_dialogs: Option<&mut dyn FnMut() -> Result<(), Stop>>,
    recover_dialog: Option<&mut dyn FnMut() -> Result<bool, Stop>>,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    quit_fn(app)?;

    let deadline = Instant::now() + Duration::from_secs_f64(grace_seconds.max(0.0));
    while !pgrep_fn(app)?.is_empty() && Instant::now() < deadline {
        if let Some(handler) = quit_dialogs.as_deref_mut() {
            handler()?;
        }
        sleep_fn(Duration::from_millis(500));
    }

    let pids = pgrep_fn(app)?;
    let forced = !pids.is_empty();
    if forced && !allow_force_kill {
        return Err(force_kill_refused(grace_seconds, &pids).into());
    }
    if forced {
        for pid in pids {
            kill_fn(pid)?;
        }
        sleep_fn(Duration::from_secs(1));
    }

    launch_fn(app, None, headless)?;

    let mut result = output::object(json!({
        "app": app,
        "grace_seconds": grace_seconds,
        "force_killed": forced,
    }));
    if forced {
        result.insert(
            "note".to_string(),
            Value::String(
                "Live ignored the quit and was force-killed; it may show a crash-recovery dialog."
                    .to_string(),
            ),
        );
    }
    if let Some(recover_fn) = recover_dialog {
        let recovered = recover_fn()?;
        result.insert("recovered".to_string(), Value::Bool(recovered));
    }
    Ok(result)
}

pub fn restart_live(
    app: &str,
    grace_seconds: f64,
    mut quit_dialogs: Option<&mut dyn FnMut() -> Result<(), Stop>>,
    recover_dialog: Option<&mut dyn FnMut() -> Result<bool, Stop>>,
    headless: bool,
    allow_force_kill: bool,
) -> Result<Map<String, Value>, Stop> {
    restart_live_with(
        app,
        grace_seconds,
        allow_force_kill,
        pgrep,
        quit_app,
        |pid| {
            let pid_str = pid.to_string();
            run_checked_app_error("kill", &["-9", &pid_str]).map_err(Stop::from)
        },
        |name, path, headless| launch_live(name, path, headless).map_err(Stop::from),
        thread::sleep,
        quit_dialogs.take(),
        recover_dialog,
        headless,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_pids_matches_only_the_app_bundle_executable() {
        let ps_output = "\
  101 /Applications/Ableton Live 12 Suite.app/Contents/MacOS/Live
  102 /usr/bin/tail
  103 /Applications/Ableton Live 12 Suite Beta.app/Contents/MacOS/Live
  104 /opt/homebrew/bin/python3
";
        assert_eq!(app_pids("Ableton Live 12 Suite", ps_output), vec![101]);
        assert!(app_pids(".", ps_output).is_empty());
    }

    #[test]
    fn restart_refuses_to_force_kill_when_not_allowed() {
        use std::cell::RefCell;
        let calls = RefCell::new(Vec::<String>::new());
        let err = restart_live_with(
            "Live",
            0.0,
            false,
            |_| Ok(vec![123]),
            |app| {
                calls.borrow_mut().push(format!("quit:{app}"));
                Ok(())
            },
            |pid| {
                calls.borrow_mut().push(format!("kill:{pid}"));
                Ok(())
            },
            |app, _, _| {
                calls.borrow_mut().push(format!("launch:{app}"));
                Ok(())
            },
            |_| {},
            None,
            None,
            false,
        )
        .expect_err("expected TIMEOUT");
        let Stop::Error(err) = err else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "TIMEOUT");
        assert_eq!(err.exit_code, ExitCode::Timeout);
        assert_eq!(
            err.message,
            "Live is still running 0s after the quit request; it was not force-killed because that loses unsaved work"
        );
        assert!(
            err.hint
                .as_deref()
                .unwrap_or("")
                .contains("--unsaved discard --yes")
        );
        assert_eq!(
            err.details.as_deref().and_then(|d| d.get("pids")),
            Some(&json!([123]))
        );
        assert_eq!(calls.into_inner(), vec!["quit:Live".to_string()]);
    }

    #[test]
    fn restart_force_kills_and_launches_when_allowed() {
        let mut killed: Vec<i64> = Vec::new();
        let mut launched: Vec<String> = Vec::new();
        let result = restart_live_with(
            "Live",
            0.0,
            true,
            |_| Ok(vec![123]),
            |_| Ok(()),
            |pid| {
                killed.push(pid);
                Ok(())
            },
            |app, _, _| {
                launched.push(app.to_string());
                Ok(())
            },
            |_| {},
            None,
            None,
            false,
        )
        .ok()
        .unwrap();
        assert_eq!(killed, vec![123]);
        assert_eq!(launched, vec!["Live".to_string()]);
        assert_eq!(result.get("force_killed"), Some(&Value::Bool(true)));
        assert!(result.get("note").is_some());
    }

    #[test]
    fn restart_does_not_kill_when_live_already_quit() {
        let mut killed = false;
        let result = restart_live_with(
            "Live",
            0.0,
            false,
            |_| Ok(vec![]),
            |_| Ok(()),
            |_| {
                killed = true;
                Ok(())
            },
            |_, _, _| Ok(()),
            |_| {},
            None,
            None,
            false,
        )
        .ok()
        .unwrap();
        assert!(!killed);
        assert_eq!(result.get("force_killed"), Some(&Value::Bool(false)));
    }

    #[test]
    fn launch_args_adds_background_flags_when_headless() {
        assert_eq!(launch_args("Live", None, false), vec!["-a", "Live"]);
        assert_eq!(
            launch_args("Live", None, true),
            vec!["-g", "-j", "-a", "Live"]
        );
        assert_eq!(
            launch_args("Live", Some("/tmp/a.als"), true),
            vec!["-g", "-j", "-a", "Live", "/tmp/a.als"]
        );
    }
}
