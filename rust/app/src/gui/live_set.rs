//! Save, open, and restart Live Sets via System Events and `open` (macOS only),
//! mirroring `src/ableton_cli/live_set.py`.

use std::path::Path;
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::live_dialog::{PROCESS_NAME, answer_dialog, handle_dialogs};
use crate::gui::live_restart::{
    DEFAULT_APP, DEFAULT_GRACE_SECONDS, is_running, launch_args, restart_live,
};
use crate::gui::macos::{self, OsaError};
use crate::gui::{expanduser, nfc_normalize, resolve_non_strict, unsupported_os_error};
use crate::output;

pub const SAVE_WAIT_SECONDS: f64 = 10.0;
pub const RESTART_WAIT_SECONDS: f64 = 120.0;

const DOCUMENTS_SCRIPT: &str = r#"
tell application "System Events"
  if not (exists process "Live") then return ""
  tell process "Live"
    set out to ""
    repeat with w in windows
      try
        set d to value of attribute "AXDocument" of w
        if d is not missing value then set out to out & d & linefeed
      end try
    end repeat
    return out
  end tell
end tell
"#;

const SAVE_SCRIPT: &str = "tell application \"System Events\" to tell process \"Live\" to click menu item \"Save Live Set\" of menu 1 of menu bar item \"File\" of menu bar 1";

const HIDE_SCRIPT: &str = r#"
tell application "System Events"
  if not (exists process "Live") then return "not_running"
  set visible of process "Live" to false
  return "hidden"
end tell
"#;

fn fail(code: &str, message: impl Into<String>, hint: &str) -> AppError {
    let exit_code = if code == "INVALID_ARGUMENT" {
        ExitCode::InvalidArgument
    } else {
        ExitCode::ExecutionFailed
    };
    AppError::with_code(code, message, Some(hint.to_string()), exit_code, None)
}

fn require_macos() -> Result<(), Stop> {
    if !macos::is_macos() {
        return Err(unsupported_os_error(
            "live-set needs macOS",
            "Save or open the Set in Live itself.",
        )
        .into());
    }
    Ok(())
}

fn is_set_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("als"))
        && path.is_file()
}

fn decode_file_url(url: &str) -> Result<String, Stop> {
    if let Some(rest) = url.strip_prefix("file://") {
        // Strip optional authority (e.g. file://localhost/...) up to the path `/...`.
        let path_part = match rest.find('/') {
            Some(idx) => &rest[idx..],
            None => "",
        };
        let path_no_query = path_part.split(['?', '#']).next().unwrap_or(path_part);
        let decoded = percent_decode(path_no_query)?;
        nfc_normalize(&decoded)
    } else if url.starts_with("file:") {
        let rest = url.strip_prefix("file:").unwrap_or("");
        let path_no_query = rest.split(['?', '#']).next().unwrap_or(rest);
        let decoded = percent_decode(path_no_query)?;
        nfc_normalize(&decoded)
    } else {
        nfc_normalize(url)
    }
}

fn percent_decode(input: &str) -> Result<String, Stop> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).map_err(|_| Stop::Fallback)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn map_osa_error(action: &str, err: &OsaError) -> Stop {
    fail(
        "INTERNAL_ERROR",
        action,
        &format!("{}. Is Live running?", err.message()),
    )
    .into()
}

pub fn document_path() -> Result<Option<String>, Stop> {
    let out = macos::osascript(DOCUMENTS_SCRIPT, Duration::from_secs(15))
        .map_err(|err| map_osa_error("Could not read Live's open Set", &err))?;
    document_path_from_output(&out)
}

pub fn document_path_from_output(output: &str) -> Result<Option<String>, Stop> {
    for line in output.lines() {
        let url = line.trim();
        if !url.is_empty() {
            return decode_file_url(url).map(Some);
        }
    }
    Ok(None)
}

fn matches_target_path(doc: Option<&str>, target: &Path) -> bool {
    let Some(doc) = doc else {
        return false;
    };
    if doc == target.to_string_lossy() {
        return true;
    }
    match std::fs::canonicalize(doc) {
        Ok(canon) => canon == target,
        Err(_) => false,
    }
}

fn is_open(target: &Path) -> Result<bool, Stop> {
    match macos::osascript(DOCUMENTS_SCRIPT, Duration::from_secs(15)) {
        Ok(out) => {
            let doc = document_path_from_output(&out)?;
            Ok(matches_target_path(doc.as_deref(), target))
        }
        Err(err @ OsaError::Failed(_)) if err.is_assistive_denied() => {
            let windows = macos::agent_desktop(&["list-windows", "--app", PROCESS_NAME])
                .map_err(|_| Stop::Fallback)?;
            let Some(arr) = windows.as_array() else {
                return Err(Stop::Fallback);
            };
            let target_stem = target.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            for win in arr {
                let title = win.get("title").and_then(Value::as_str).unwrap_or("");
                if nfc_normalize(title)? == target_stem {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Err(_) => Err(Stop::Fallback),
    }
}

pub fn parse_hide_outcome(output: &str) -> Result<Map<String, Value>, Stop> {
    if output.trim() == "not_running" {
        return Err(fail(
            "INTERNAL_ERROR",
            "Ableton Live is not running",
            "Start Live first, e.g. 'ableton-cli --headless live-set start'.",
        )
        .into());
    }
    Ok(output::object(json!({ "hidden": true })))
}

pub fn hide_live() -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let out = macos::osascript(HIDE_SCRIPT, Duration::from_secs(15))
        .map_err(|err| map_osa_error("Could not hide Ableton Live", &err))?;
    parse_hide_outcome(&out)
}

pub fn hide_best_effort() -> bool {
    macos::osascript(HIDE_SCRIPT, Duration::from_secs(15)).is_ok_and(|out| out.trim() == "hidden")
}

pub fn save_set() -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let Some(path) = document_path()? else {
        return Err(fail(
            "INTERNAL_ERROR",
            "The open Set has never been saved, so it has no file to save to",
            "Save it once in Live (File > Save Live Set As...), then use 'live-set save'.",
        )
        .into());
    };
    macos::osascript(SAVE_SCRIPT, Duration::from_secs(15))
        .map_err(|err| map_osa_error("Could not save Live's open Set", &err))?;
    thread::sleep(Duration::from_secs(1));
    let mut dialogs = Vec::new();
    handle_dialogs(|| Ok(true), SAVE_WAIT_SECONDS, false, "fail", &mut dialogs)?;
    Ok(output::object(json!({
        "saved": true,
        "path": path,
        "dialogs": Value::Array(dialogs.into_iter().map(Value::Object).collect()),
    })))
}

pub fn open_set(
    path: &str,
    unsaved: &str,
    recover: bool,
    app: &str,
    headless: bool,
    wait_seconds: f64,
    handled: &mut Vec<Map<String, Value>>,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let normalized = nfc_normalize(path)?;
    let expanded = expanduser(&normalized)?;
    let target = resolve_non_strict(&expanded)?;
    if !is_set_file(&target) {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Not a Live Set file: {}", target.display()),
            "Pass an existing .als file.",
        )
        .into());
    }
    let target_str = target.to_string_lossy().into_owned();
    let open_args = launch_args(app, Some(&target_str), headless);
    let open_refs: Vec<&str> = open_args.iter().map(String::as_str).collect();
    macos::run_checked_fallback("open", &open_refs)?;
    let opened = handle_dialogs(|| is_open(&target), wait_seconds, recover, unsaved, handled)?;
    if headless {
        hide_best_effort();
    }
    Ok(output::object(json!({
        "opened": opened,
        "path": target_str,
        "dialogs": Value::Array(handled.iter().cloned().map(Value::Object).collect()),
    })))
}

pub fn start_set(
    mut ping: impl FnMut() -> bool,
    path: Option<&str>,
    unsaved: &str,
    recover: bool,
    app: &str,
    headless: bool,
    wait_seconds: f64,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    if let Some(p) = path {
        let expanded = expanduser(p)?;
        if !is_set_file(&expanded) {
            return Err(fail(
                "INVALID_ARGUMENT",
                format!("Not a Live Set file: {p}"),
                "Pass an existing .als file to --path.",
            )
            .into());
        }
    }
    let already_running = is_running(app)?;
    if !already_running {
        let open_args = launch_args(app, None, headless);
        let open_refs: Vec<&str> = open_args.iter().map(String::as_str).collect();
        macos::run_checked_fallback("open", &open_refs)?;
    }
    let mut handled: Vec<Map<String, Value>> = Vec::new();
    let wait_ready = |ping_fn: &mut dyn FnMut() -> bool,
                      handled_buf: &mut Vec<Map<String, Value>>|
     -> Result<(), Stop> {
        let ready = handle_dialogs(
            || Ok(ping_fn()),
            wait_seconds,
            recover,
            unsaved,
            handled_buf,
        )?;
        if !ready {
            let details = output::object(json!({
                "handled": Value::Array(handled_buf.iter().cloned().map(Value::Object).collect()),
            }));
            return Err(AppError::with_code(
                "TIMEOUT",
                format!("Live did not answer ping within {wait_seconds:.0}s after start"),
                Some(
                    "Check Live's window for a dialog, then run 'ableton-cli wait-ready'."
                        .to_string(),
                ),
                ExitCode::Timeout,
                Some(details),
            )
            .into());
        }
        Ok(())
    };

    wait_ready(&mut ping, &mut handled)?;
    let mut hidden = if headless { hide_best_effort() } else { false };
    let mut opened_val = Value::Null;
    if let Some(target_path) = path {
        let open_res = open_set(
            target_path,
            unsaved,
            recover,
            app,
            headless,
            wait_seconds,
            &mut handled,
        )?;
        let opened = open_res
            .get("opened")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !opened {
            let details = output::object(json!({
                "handled": Value::Array(handled.iter().cloned().map(Value::Object).collect()),
            }));
            return Err(AppError::with_code(
                "TIMEOUT",
                format!("Live did not finish opening {target_path} within {wait_seconds:.0}s"),
                Some(
                    "Check Live's window for a dialog, then run 'ableton-cli wait-ready'."
                        .to_string(),
                ),
                ExitCode::Timeout,
                Some(details),
            )
            .into());
        }
        opened_val = Value::Bool(true);
        wait_ready(&mut ping, &mut handled)?;
        if headless {
            hidden = hide_best_effort() || hidden;
        }
    }

    Ok(output::object(json!({
        "app": app,
        "already_running": already_running,
        "headless": headless,
        "hidden": hidden,
        "path": path,
        "opened": opened_val,
        "ready": true,
        "dialogs": Value::Array(handled.into_iter().map(Value::Object).collect()),
    })))
}

#[allow(clippy::too_many_arguments)]
pub fn restart_set(
    mut ping: impl FnMut() -> bool,
    save: bool,
    path: Option<&str>,
    unsaved: &str,
    recover: bool,
    app: &str,
    headless: bool,
    wait_seconds: f64,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    if let Some(p) = path {
        let expanded = expanduser(p)?;
        if !is_set_file(&expanded) {
            return Err(fail(
                "INVALID_ARGUMENT",
                format!("Not a Live Set file: {p}"),
                "Pass an existing .als file to --path.",
            )
            .into());
        }
    }

    let mut handled: Vec<Map<String, Value>> = Vec::new();
    let target: Option<String> = if save {
        let saved = save_set()?;
        if let Some(Value::Array(arr)) = saved.get("dialogs") {
            for item in arr {
                if let Value::Object(map) = item {
                    handled.push(map.clone());
                }
            }
        }
        match path {
            Some(p) => Some(p.to_string()),
            None => saved
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    } else {
        match path {
            Some(p) => Some(p.to_string()),
            None => document_path()?,
        }
    };

    // Pass quit_dialogs closure mutating a local buffer; merge into `handled` afterward.
    let mut quit_handled = handled.clone();
    let mut quit_dialogs = || -> Result<(), Stop> {
        let _ = answer_dialog(&mut quit_handled, recover, unsaved)?;
        Ok(())
    };
    let restarted = restart_live(
        app,
        DEFAULT_GRACE_SECONDS,
        Some(&mut quit_dialogs),
        None,
        headless,
    )?;
    handled = quit_handled;

    let wait_ready = |ping_fn: &mut dyn FnMut() -> bool,
                      handled_buf: &mut Vec<Map<String, Value>>|
     -> Result<(), Stop> {
        let ready = handle_dialogs(
            || Ok(ping_fn()),
            wait_seconds,
            recover,
            unsaved,
            handled_buf,
        )?;
        if !ready {
            let details = output::object(json!({
                "handled": Value::Array(handled_buf.iter().cloned().map(Value::Object).collect()),
            }));
            return Err(AppError::with_code(
                "TIMEOUT",
                format!("Live did not answer ping within {wait_seconds:.0}s after the restart"),
                Some(
                    "Check Live's window for a dialog, then run 'ableton-cli wait-ready'."
                        .to_string(),
                ),
                ExitCode::Timeout,
                Some(details),
            )
            .into());
        }
        Ok(())
    };

    wait_ready(&mut ping, &mut handled)?;
    if headless {
        hide_best_effort();
    }

    let mut opened_val = Value::Null;
    if let Some(ref target_path) = target {
        let open_res = open_set(
            target_path,
            unsaved,
            recover,
            app,
            headless,
            wait_seconds,
            &mut handled,
        )?;
        let opened = open_res
            .get("opened")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !opened {
            let details = output::object(json!({
                "handled": Value::Array(handled.iter().cloned().map(Value::Object).collect()),
            }));
            return Err(AppError::with_code(
                "TIMEOUT",
                format!("Live did not finish opening {target_path} within {wait_seconds:.0}s"),
                Some(
                    "Check Live's window for a dialog, then run 'ableton-cli wait-ready'."
                        .to_string(),
                ),
                ExitCode::Timeout,
                Some(details),
            )
            .into());
        }
        opened_val = Value::Bool(true);
        wait_ready(&mut ping, &mut handled)?;
        if headless {
            hide_best_effort();
        }
    }

    let force_killed = restarted
        .get("force_killed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let _ = DEFAULT_APP;
    Ok(output::object(json!({
        "app": app,
        "force_killed": force_killed,
        "saved": save,
        "path": target,
        "opened": opened_val,
        "ready": true,
        "dialogs": Value::Array(handled.into_iter().map(Value::Object).collect()),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_path_decodes_file_urls_and_normalizes_nfd_hangul() {
        let url = "file:///Users/me/Music/My%20Idea%20Project/My%20Idea.als\n";
        assert_eq!(
            document_path_from_output(url).ok().flatten().as_deref(),
            Some("/Users/me/Music/My Idea Project/My Idea.als")
        );
        assert_eq!(document_path_from_output("").ok().flatten(), None);

        // NFD Hangul -> NFC
        let nfd = "file:///Users/me/\u{1102}\u{1165}.als\n";
        assert_eq!(
            document_path_from_output(nfd).ok().flatten().as_deref(),
            Some("/Users/me/너.als")
        );
    }

    #[test]
    fn map_osa_error_formats_internal_error_with_hint() {
        let stop = map_osa_error(
            "Could not read Live's open Set",
            &OsaError::Failed("osascript disabled".to_string()),
        );
        match stop {
            Stop::Error(err) => {
                assert_eq!(err.code, "INTERNAL_ERROR");
                assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
                assert_eq!(err.message, "Could not read Live's open Set");
                assert_eq!(
                    err.hint.as_deref(),
                    Some("osascript disabled. Is Live running?")
                );
            }
            Stop::Fallback => panic!("expected Stop::Error"),
        }
    }

    #[test]
    fn parse_hide_outcome_handles_hidden_and_not_running() {
        let ok = parse_hide_outcome("hidden\n").ok().unwrap();
        assert_eq!(ok.get("hidden"), Some(&Value::Bool(true)));
        let Err(Stop::Error(err)) = parse_hide_outcome("not_running\n") else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INTERNAL_ERROR");
        assert!(err.message.contains("not running"));
    }
}
