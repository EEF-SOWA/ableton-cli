//! Save, open, and restart Live Sets via System Events and `open` (macOS only),
//! mirroring `src/ableton_cli/live_set.py`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::live_ax::focus_lost;
use crate::gui::live_dialog::{
    LiveDialog, PROCESS_NAME, answer_dialog, click_button, dialog_kind, escape_applescript_string,
    handle_dialogs, handle_dialogs_with, read_live_dialog, read_live_dialog_strict,
};
use crate::gui::live_menu::click_menu;
use crate::gui::live_restart::{
    DEFAULT_APP, DEFAULT_GRACE_SECONDS, is_running, launch_args, restart_live,
};
use crate::gui::macos::{self, OsaError};
use crate::gui::{expanduser, nfc_normalize, resolve_non_strict, unsupported_os_error};
use crate::liveset::media::find_project_root;
use crate::output;
use crate::pystr;

pub const SAVE_WAIT_SECONDS: f64 = 10.0;
pub const RESTART_WAIT_SECONDS: f64 = 120.0;
pub const WINDOW_WAIT_SECONDS: f64 = 10.0;
pub const NEW_WAIT_SECONDS: f64 = 60.0;
pub const EXPORT_WAIT_SECONDS: f64 = 600.0;

const EXPORT_WINDOW: &str = "Export Audio/Video";
const SAVE_WINDOW: &str = "Save";
const CANCEL_LABELS: [&str; 2] = ["cancel", "취소"];

// `entire contents` must be stored first: iterating it inline silently finds nothing.
const EXPORT_PRESS_SCRIPT: &str = r#"
tell application "System Events" to tell process "Live"
  set els to entire contents of window "Export Audio/Video"
  repeat with e in els
    try
      if (value of attribute "AXIdentifier" of e) is "Base.FinalButtonsBox.ExportButton" then
        perform action "AXPress" of e
        return "pressed"
      end if
    end try
  end repeat
  return ""
end tell
"#;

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

// A notice naming the save itself is a failed save even when it also matches a harmless notice.
const SAVE_FAILURE_WORDS: [&str; 7] = [
    "save",
    "saving",
    "disk",
    "permission",
    "저장",
    "디스크",
    "권한",
];

fn recover_after_restart(recover: Option<bool>, force_killed: bool) -> Option<bool> {
    recover.filter(|recover| *recover || !force_killed)
}

fn is_harmless_notice(entry: &Map<String, Value>) -> bool {
    let message = entry.get("text").and_then(Value::as_str).unwrap_or("");
    let buttons = entry
        .get("buttons")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let dialog = LiveDialog {
        message: message.to_string(),
        buttons,
    };
    let lower = dialog.message.to_lowercase();
    dialog_kind(&dialog) == Some("dismiss") && !SAVE_FAILURE_WORDS.iter().any(|w| lower.contains(w))
}

fn finish_save_set(
    path: &str,
    settled: bool,
    dialogs: Vec<Map<String, Value>>,
) -> Result<Map<String, Value>, Stop> {
    let unexpected: Vec<&Map<String, Value>> = dialogs
        .iter()
        .filter(|entry| !is_harmless_notice(entry))
        .collect();
    if !unexpected.is_empty() || !settled {
        let shown: Vec<&Map<String, Value>> = if !unexpected.is_empty() {
            unexpected
        } else {
            dialogs.iter().collect()
        };
        let texts: Vec<&str> = shown
            .iter()
            .map(|entry| entry.get("text").and_then(Value::as_str).unwrap_or(""))
            .collect();
        let details = output::object(json!({
            "saved": false,
            "path": path,
            "dialogs": Value::Array(dialogs.iter().cloned().map(Value::Object).collect()),
        }));
        return Err(AppError::with_code(
            "INTERNAL_ERROR",
            format!(
                "Live showed a dialog while saving: {}",
                pystr::repr_str(&texts.join("; "))
            ),
            Some("The Set may not be saved. Check it in Live, then save again.".to_string()),
            ExitCode::ExecutionFailed,
            Some(details),
        )
        .into());
    }
    Ok(output::object(json!({
        "saved": true,
        "path": path,
        "dialogs": Value::Array(dialogs.into_iter().map(Value::Object).collect()),
    })))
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
    let mut dialogs: Vec<Map<String, Value>> = Vec::new();
    let settled = handle_dialogs_with(
        || Ok(read_live_dialog_strict()?.is_none()),
        SAVE_WAIT_SECONDS,
        Some(false),
        "fail",
        &mut dialogs,
        read_live_dialog_strict,
        click_button,
    )?;
    finish_save_set(&path, settled, dialogs)
}

fn run_script(script: &str, action: &str) -> Result<String, Stop> {
    macos::osascript(script, Duration::from_secs(15)).map_err(|err| map_osa_error(action, &err))
}

fn window_exists(name: &str) -> Result<bool, Stop> {
    let script = format!(
        "tell application \"System Events\" to tell process \"{PROCESS_NAME}\" to return \
         exists window \"{}\"",
        escape_applescript_string(name)
    );
    let out = run_script(&script, &format!("Could not read Live's {name} window"))?;
    Ok(out.trim() == "true")
}

fn wait_for(
    mut check: impl FnMut() -> Result<bool, Stop>,
    timeout: f64,
    interval: f64,
) -> Result<bool, Stop> {
    // Slept time ends it in tests; the wall clock bounds it when osascript or ping block.
    let (mut waited, start) = (0.0, Instant::now());
    loop {
        if check()? {
            return Ok(true);
        }
        if waited >= timeout || start.elapsed().as_secs_f64() >= timeout {
            return Ok(false);
        }
        thread::sleep(Duration::from_secs_f64(interval));
        waited += interval;
    }
}

// Live can be slow to answer System Events while it renders: a failed check is "not yet".
fn window_gone(name: &str) -> bool {
    matches!(window_exists(name), Ok(false))
}

fn wait_window(name: &str) -> Result<(), Stop> {
    if !wait_for(|| window_exists(name), WINDOW_WAIT_SECONDS, 0.5)? {
        return Err(fail(
            "INTERNAL_ERROR",
            format!("Live's {name} window did not open"),
            "Check Live's window for a dialog, then retry.",
        )
        .into());
    }
    Ok(())
}

/// `PurePath.suffix`: the last `.part` of a name that neither starts nor ends with it.
fn py_suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

/// The resolved target of a GUI save or export; it must be new, in an existing folder.
pub fn new_destination(path: &str, suffix: Option<&str>) -> Result<PathBuf, Stop> {
    let target = Path::new(path);
    if !target.is_absolute() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Destination must be an absolute path: {path}"),
            "Pass an absolute --path such as /Users/me/Music/demo.als.",
        )
        .into());
    }
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(suffix) = suffix
        && py_suffix(&name).to_lowercase() != suffix
    {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Destination must end in {suffix}: {path}"),
            &format!("Pass a {suffix} file."),
        )
        .into());
    }
    let parent = target.parent().unwrap_or(Path::new("/"));
    if !parent.is_dir() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("The folder of {path} does not exist"),
            "Create the folder first, or pass a path in an existing one.",
        )
        .into());
    }
    if target.exists() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Destination already exists: {path}"),
            "Pass a new file name; Live's save panel would ask to replace it.",
        )
        .into());
    }
    let parent = fs::canonicalize(parent).map_err(|_| Stop::Fallback)?;
    Ok(parent.join(name))
}

/// Go To (cmd+shift+G) takes the folder; its value is set through AX because keystroke drops
/// characters. Keys go to the frontmost app, so each one is sent only while that is Live.
pub fn save_panel_script(folder: &str, name: &str) -> String {
    format!(
        r#"
tell application "System Events" to tell process "{PROCESS_NAME}"
  set frontmost to true
  repeat 20 times
    if frontmost then exit repeat
    delay 0.1
  end repeat
  if not frontmost then return "focus_lost"
  key code 5 using {{command down, shift down}} -- G key: keystroke fails under a Korean input
  -- Reading AXFocusedUIElement here takes ~24s; the Go To sheet's field answers at once.
  repeat 20 times
    if exists sheet 1 of window "{SAVE_WINDOW}" then exit repeat
    delay 0.1
  end repeat
  if not (exists sheet 1 of window "{SAVE_WINDOW}") then return "no_path_field"
  set f to text field 1 of sheet 1 of window "{SAVE_WINDOW}"
  if (value of attribute "AXIdentifier" of f) is not "PathTextField" then return "no_path_field"
  set value of f to "{}"
  if not frontmost then return "focus_lost"
  key code 36
  delay 0.8
  set value of text field 1 of window "{SAVE_WINDOW}" to "{}"
  click button "Save" of window "{SAVE_WINDOW}"
  return "saved"
end tell
"#,
        escape_applescript_string(folder),
        escape_applescript_string(name)
    )
}

fn fill_save_panel(target: &Path) -> Result<(), Stop> {
    let folder = target.parent().unwrap_or(Path::new("/")).to_string_lossy();
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let script = save_panel_script(&folder, &name);
    save_panel_outcome(run_script(&script, "Could not fill Live's Save panel")?.trim())
}

fn save_panel_outcome(outcome: &str) -> Result<(), Stop> {
    match outcome {
        "saved" => Ok(()),
        "focus_lost" => Err(focus_lost(
            "Live's Save panel",
            "Close the Save window in Live, then retry and leave Live in front.",
        )),
        _ => Err(fail(
            "INTERNAL_ERROR",
            "Live's Save panel did not open its Go To field",
            "Close the Save window in Live, then retry.",
        )
        .into()),
    }
}

/// File > New Live Set. Live's "save changes?" dialog is cancelled and reported, never
/// answered; done once the open Set is untitled and the Remote Script answers ping.
pub fn new_set(mut ping: impl FnMut() -> bool) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    click_menu("File", "New Live Set")?;
    thread::sleep(Duration::from_secs(1));
    let ready = wait_for(
        || {
            let Some(dialog) = read_live_dialog() else {
                return Ok(document_path()?.is_none() && ping());
            };
            if dialog_kind(&dialog) != Some("unsaved") {
                return Ok(false);
            }
            let cancel = dialog
                .buttons
                .iter()
                .find(|b| CANCEL_LABELS.contains(&b.to_lowercase().as_str()))
                .cloned();
            if let Some(label) = &cancel {
                click_button(label)?;
            }
            let details = output::object(json!({
                "dialog": {"text": dialog.message, "buttons": dialog.buttons},
                "clicked": cancel,
            }));
            Err(AppError::with_code(
                "CONFIRMATION_REQUIRED",
                format!(
                    "Live asks to save changes before a new Set: {}",
                    pystr::repr_str(&dialog.message)
                ),
                Some(
                    "Save the open Set first (ableton-cli live-set save, or song save --path for \
                     an untitled Set) or discard its changes in Live, then retry."
                        .to_string(),
                ),
                ExitCode::ExecutionFailed,
                Some(details),
            )
            .into())
        },
        NEW_WAIT_SECONDS,
        0.5,
    )?;
    if !ready {
        return Err(AppError::with_code(
            "TIMEOUT",
            format!("Live did not open a new Set within {NEW_WAIT_SECONDS:.0}s"),
            Some(
                "Check Live's window for a dialog, then run 'ableton-cli wait-ready'.".to_string(),
            ),
            ExitCode::Timeout,
            None,
        )
        .into());
    }
    Ok(output::object(json!({ "created": true, "via": "gui" })))
}

/// Where Live saves `target` outside a Live project folder: a "<name> Project" folder next to it.
/// A Set already there would make Live ask to replace it, unless `target` is in a project folder.
fn new_project_destination(target: &Path) -> Result<PathBuf, Stop> {
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let in_project = target
        .parent()
        .unwrap_or(Path::new("/"))
        .join(format!("{stem} Project"))
        .join(target.file_name().unwrap_or_default());
    if find_project_root(target).is_none() && in_project.exists() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Destination already exists: {}", in_project.display()),
            "Pass a new file name; Live's save panel would ask to replace it.",
        )
        .into());
    }
    Ok(in_project)
}

/// File > Save Live Set As... to a new .als; the open Set must then be that file.
pub fn save_set_as(path: &str) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let target = new_destination(path, Some(".als"))?;
    let in_project = new_project_destination(&target)?;
    click_menu("File", "Save Live Set As...")?;
    wait_window(SAVE_WINDOW)?;
    fill_save_panel(&target)?;
    let mut saved_path = None;
    let saved = wait_for(
        || {
            let doc = document_path()?;
            saved_path = [&target, &in_project]
                .into_iter()
                .find(|t| matches_target_path(doc.as_deref(), t))
                .cloned();
            Ok(saved_path.is_some())
        },
        SAVE_WAIT_SECONDS,
        0.5,
    )?;
    if !saved {
        let doc = document_path()?.unwrap_or_else(|| "None".to_string());
        return Err(fail(
            "INTERNAL_ERROR",
            format!(
                "Live's open Set is {doc}, not {}, after Save Live Set As",
                target.display()
            ),
            "Check Live's window for a dialog and where the Set was saved.",
        )
        .into());
    }
    Ok(output::object(
        json!({ "saved": true, "path": saved_path.unwrap_or(target).to_string_lossy(), "via": "gui" }),
    ))
}

/// Files named like target (same stem, any extensions) that were not in before.
pub fn created_files(target: &Path, before: &BTreeSet<String>) -> Vec<String> {
    let parent = target.parent().unwrap_or(Path::new("/"));
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Names compare as NFC: the file system may hand them back decomposed.
    let nfc = |text: &str| nfc_normalize(text).unwrap_or_else(|_| text.to_string());
    let stem_dot = nfc(&format!(
        "{}.",
        &name[..name.len() - py_suffix(&name).len()]
    ));
    let name = nfc(&name);
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut files: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let raw_name = entry.file_name().to_string_lossy().into_owned();
            let full = parent.join(&raw_name).to_string_lossy().into_owned();
            let entry_name = nfc(&raw_name);
            ((entry_name == name || entry_name.starts_with(&stem_dot)) && !before.contains(&full))
                .then_some(full)
        })
        .collect();
    files.sort();
    files
}

/// File > Export Audio/Video... with the dialog's current settings, saved as path.
/// Reports every new file with path's stem (Encode MP3 adds a sibling .mp3).
pub fn export_audio(
    path: &str,
    mut ping: impl FnMut() -> bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let target = new_destination(path, None)?;
    let before: BTreeSet<String> = created_files(&target, &BTreeSet::new())
        .into_iter()
        .collect();
    click_menu("File", "Export Audio/Video...")?;
    wait_window(EXPORT_WINDOW)?;
    let pressed = run_script(EXPORT_PRESS_SCRIPT, "Could not press Live's Export button")?;
    if pressed.trim() != "pressed" {
        return Err(fail(
            "INTERNAL_ERROR",
            "Live's Export button was not found in the Export Audio/Video window",
            "Close the Export Audio/Video window in Live, then retry.",
        )
        .into());
    }
    wait_window(SAVE_WINDOW)?;
    fill_save_panel(&target)?;
    let mut files: Vec<String> = Vec::new();
    let mut sizes: Vec<(String, u64)> = Vec::new();
    let rendered = wait_for(
        || {
            if !(window_gone(EXPORT_WINDOW) && window_gone(SAVE_WINDOW)) {
                return Ok(false);
            }
            files = created_files(&target, &before);
            let now: Vec<(String, u64)> = files
                .iter()
                .map(|f| (f.clone(), fs::metadata(f).map_or(0, |m| m.len())))
                .collect();
            // A size unchanged over one poll, and a Remote Script that answers, mean Live is done.
            let stable = !now.is_empty() && now == sizes;
            sizes = now;
            Ok(stable && ping())
        },
        EXPORT_WAIT_SECONDS,
        1.0,
    )?;
    if !rendered {
        return Err(AppError::with_code(
            "TIMEOUT",
            format!("Live did not finish exporting {path} within {EXPORT_WAIT_SECONDS:.0}s"),
            Some("Check Live's window for the export progress or a dialog.".to_string()),
            ExitCode::Timeout,
            Some(output::object(json!({ "files": files }))),
        )
        .into());
    }
    Ok(output::object(json!({
        "exported": true,
        "path": path,
        "files": files,
        "via": "gui",
    })))
}

pub fn open_set(
    path: &str,
    unsaved: &str,
    recover: Option<bool>,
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
    macos::run_checked("open", &open_refs)?;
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
    recover: Option<bool>,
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
        macos::run_checked("open", &open_refs)?;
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
    recover: Option<bool>,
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
        match answer_dialog(&mut quit_handled, recover, unsaved) {
            Ok(_) => Ok(()),
            Err(Stop::Error(err)) if err.code != "CONFIRMATION_REQUIRED" => Ok(()),
            Err(other) => Err(other),
        }
    };
    let restarted = restart_live(
        app,
        DEFAULT_GRACE_SECONDS,
        Some(&mut quit_dialogs),
        None,
        headless,
        unsaved == "discard",
    )?;
    handled = quit_handled;
    let force_killed = restarted
        .get("force_killed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // The kill itself caused the recovery dialog: declining it would discard the user's work.
    let policy_recover = recover_after_restart(recover, force_killed);

    let wait_ready = |ping_fn: &mut dyn FnMut() -> bool,
                      handled_buf: &mut Vec<Map<String, Value>>|
     -> Result<(), Stop> {
        let ready = handle_dialogs(
            || Ok(ping_fn()),
            wait_seconds,
            policy_recover,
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
            policy_recover,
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
    use crate::liveset::media::PROJECT_INFO_DIR;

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

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-live-set-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(&dir).unwrap()
    }

    fn invalid(result: Result<PathBuf, Stop>) -> String {
        match result {
            Err(Stop::Error(err)) => {
                assert_eq!(err.code, "INVALID_ARGUMENT");
                assert_eq!(err.exit_code, ExitCode::InvalidArgument);
                err.message
            }
            _ => panic!("expected INVALID_ARGUMENT"),
        }
    }

    #[test]
    fn new_project_destination_rejects_an_existing_set() {
        let dir = temp_dir("project-dest");
        let target = dir.join("Demo.als");
        let in_project = dir.join("Demo Project").join("Demo.als");
        assert_eq!(
            new_project_destination(&target).ok(),
            Some(in_project.clone())
        );
        fs::create_dir_all(in_project.parent().unwrap()).unwrap();
        fs::write(&in_project, b"x").unwrap();
        assert_eq!(
            invalid(new_project_destination(&target)),
            format!("Destination already exists: {}", in_project.display())
        );
        // Inside a project folder Live saves at the target itself.
        fs::create_dir_all(dir.join(PROJECT_INFO_DIR)).unwrap();
        assert!(new_project_destination(&target).is_ok());
    }

    #[test]
    fn new_destination_needs_a_new_absolute_path_in_an_existing_folder() {
        let dir = temp_dir("dest");
        fs::write(dir.join("taken.wav"), b"x").unwrap();
        let taken = dir.join("taken.wav").to_string_lossy().into_owned();
        assert_eq!(
            invalid(new_destination(&taken, None)),
            format!("Destination already exists: {taken}")
        );
        assert_eq!(
            invalid(new_destination("demo.wav", None)),
            "Destination must be an absolute path: demo.wav"
        );
        let missing = dir.join("missing/a.wav").to_string_lossy().into_owned();
        assert_eq!(
            invalid(new_destination(&missing, None)),
            format!("The folder of {missing} does not exist")
        );
        let wav = dir.join("Idea.wav").to_string_lossy().into_owned();
        assert_eq!(
            invalid(new_destination(&wav, Some(".als"))),
            format!("Destination must end in .als: {wav}")
        );
        let als = dir.join("Idea.ALS").to_string_lossy().into_owned();
        assert_eq!(
            new_destination(&als, Some(".als")).ok(),
            Some(dir.join("Idea.ALS"))
        );
    }

    #[test]
    fn created_files_lists_new_files_with_the_target_stem() {
        let dir = temp_dir("created");
        fs::write(dir.join("demo.old"), b"x").unwrap();
        let target = dir.join("demo.wav");
        let before: BTreeSet<String> = created_files(&target, &BTreeSet::new())
            .into_iter()
            .collect();
        for name in ["demo.wav", "demo.mp3", "demox.wav", "other.wav"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        assert_eq!(
            created_files(&target, &before),
            vec![path("demo.mp3"), path("demo.wav")]
        );
        assert_eq!(py_suffix(".als"), "");
        assert_eq!(py_suffix("a.b.als"), ".als");
    }

    #[test]
    fn save_panel_script_escapes_the_folder_and_name() {
        let script = save_panel_script("/Users/me/My \"Mix\"", "a\\b.wav");
        assert!(script.contains("set value of f to \"/Users/me/My \\\"Mix\\\"\""));
        assert!(script.contains("window \"Save\" to \"a\\\\b.wav\""));
        assert!(script.contains("using {command down, shift down}"));
    }

    #[test]
    fn save_panel_sends_every_key_only_while_live_is_in_front() {
        let script = save_panel_script("/tmp", "a.als");
        let lines: Vec<&str> = script.lines().map(str::trim).collect();
        let keys: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].starts_with("key code"))
            .collect();
        assert_eq!(keys.len(), 2);
        for i in keys {
            assert_eq!(lines[i - 1], r#"if not frontmost then return "focus_lost""#);
        }
        assert!(save_panel_outcome("saved").is_ok());
        for (outcome, message) in [
            ("focus_lost", "Another app came to the front"),
            ("no_path_field", "did not open its Go To field"),
        ] {
            let Err(Stop::Error(err)) = save_panel_outcome(outcome) else {
                panic!("expected an error");
            };
            assert_eq!(err.code, "INTERNAL_ERROR");
            assert!(err.message.contains(message));
        }
    }

    #[test]
    fn save_set_accepts_only_harmless_dialogs() {
        let harmless = finish_save_set(
            "/tmp/a.als",
            true,
            vec![output::object(json!({
                "text": "Audio is disabled.",
                "buttons": ["OK"],
                "clicked": "OK",
            }))],
        )
        .ok()
        .unwrap();
        assert_eq!(harmless["saved"], true);
        assert_eq!(harmless["path"], "/tmp/a.als");

        for text in [
            "The document could not be saved.",
            "Disk is missing",
            "Something odd",
        ] {
            let err = finish_save_set(
                "/tmp/a.als",
                true,
                vec![output::object(json!({
                    "text": text,
                    "buttons": ["OK"],
                    "clicked": "OK",
                }))],
            )
            .expect_err("expected save failure");
            let Stop::Error(err) = err else {
                panic!("expected Stop::Error");
            };
            assert_eq!(err.code, "INTERNAL_ERROR");
            assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
            assert!(err.message.contains(text));
            assert_eq!(
                err.details.as_deref().and_then(|d| d.get("saved")),
                Some(&json!(false))
            );
        }
    }

    #[test]
    fn save_set_fails_when_the_dialog_check_never_settles() {
        let err =
            finish_save_set("/tmp/a.als", false, Vec::new()).expect_err("expected save failure");
        let Stop::Error(err) = err else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INTERNAL_ERROR");
        assert_eq!(
            err.details.as_deref().and_then(|d| d.get("saved")),
            Some(&json!(false))
        );
    }

    #[test]
    fn force_kill_disables_auto_decline_of_recovery_dialog() {
        assert_eq!(recover_after_restart(Some(false), true), None);
        assert_eq!(recover_after_restart(Some(true), true), Some(true));
        assert_eq!(recover_after_restart(Some(false), false), Some(false));
        assert_eq!(recover_after_restart(Some(true), false), Some(true));
    }

    #[test]
    fn restart_leaves_recovery_open_without_an_explicit_answer() {
        assert_eq!(recover_after_restart(None, false), None);
        assert_eq!(recover_after_restart(None, true), None);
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
