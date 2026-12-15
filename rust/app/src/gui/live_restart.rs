//! Restart Ableton Live cleanly (quit -> grace period -> force-kill -> relaunch),
//! mirroring `src/ableton_cli/live_restart.py`.

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::macos;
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

pub fn restart_live(
    app: &str,
    grace_seconds: f64,
    mut quit_dialogs: Option<&mut dyn FnMut() -> Result<(), Stop>>,
    recover_dialog: Option<&mut dyn FnMut() -> Result<bool, Stop>>,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    quit_app(app)?;

    let deadline = Instant::now() + Duration::from_secs_f64(grace_seconds.max(0.0));
    while !pgrep(app)?.is_empty() && Instant::now() < deadline {
        if let Some(ref mut handler) = quit_dialogs {
            handler()?;
        }
        thread::sleep(Duration::from_millis(500));
    }

    let pids = pgrep(app)?;
    let forced = !pids.is_empty();
    if forced {
        for pid in pids {
            let pid_str = pid.to_string();
            run_checked_app_error("kill", &["-9", &pid_str])?;
        }
        thread::sleep(Duration::from_secs(1));
    }

    launch_live(app, None, headless)?;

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
