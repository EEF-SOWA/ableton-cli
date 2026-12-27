//! Detect and answer Live's blocking modal dialogs (macOS only),
//! mirroring `src/ableton_cli/live_dialog.py`.

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::macos::{self, OsaError};
use crate::gui::py_repr_str_list;
use crate::output;
use crate::pystr;

pub const PROCESS_NAME: &str = "Live";
const RECOVER_MESSAGE_WORDS: [&str; 2] = ["recover", "복구"];
const RECOVER_BUTTON_LABELS: [&str; 4] = ["yes", "recover", "예", "복구"];
const AX_DIALOG_SURFACES: [&str; 2] = ["alert", "sheet"];
pub const UNSAVED_CHOICES: [&str; 3] = ["save", "discard", "fail"];

/// Live's dialog, or its main window: a shown plug-in window floats above both as window 1.
pub(crate) const FRONT_WINDOW: &str = r#"(first window whose subrole is not "AXFloatingWindow")"#;

const READ_SCRIPT: &str = r#"
tell application "System Events"
  if not (exists process "Live") then return ""
  tell process "Live"
    if (count of windows) is 0 then return ""
    set g to missing value
    try
      set g to group 1 of (first window whose subrole is not "AXFloatingWindow")
    end try
    if g is missing value then return ""
    set out to ""
    repeat with t in (every static text of g)
      set out to out & "T|" & (value of t as text) & linefeed
    end repeat
    repeat with b in (every button of g)
      set label to description of b
      if label is missing value then set label to title of b
      if label is missing value then set label to name of b
      set out to out & "B|" & (label as text) & linefeed
    end repeat
    return out
  end tell
end tell
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveDialog {
    pub message: String,
    pub buttons: Vec<String>,
}

impl LiveDialog {
    pub fn is_recovery(&self) -> bool {
        let lower = self.message.to_lowercase();
        let has_word = RECOVER_MESSAGE_WORDS.iter().any(|w| lower.contains(w));
        let has_btn = self
            .buttons
            .iter()
            .any(|b| RECOVER_BUTTON_LABELS.contains(&b.to_lowercase().as_str()));
        has_word && has_btn
    }

    pub fn to_value(&self) -> Value {
        json!({
            "message": self.message,
            "buttons": self.buttons,
            "recovery": self.is_recovery(),
        })
    }
}

pub fn escape_applescript_string(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

pub fn parse_dialog(output: &str) -> Option<LiveDialog> {
    let mut messages: Vec<String> = Vec::new();
    let mut buttons: Vec<String> = Vec::new();
    for line in output.split(['\n', '\r']) {
        if line.is_empty() {
            continue;
        }
        let (kind, text) = match line.split_once('|') {
            Some((k, t)) => (k, t),
            None => (line, ""),
        };
        if kind == "T" {
            let text_str = text.to_string();
            if !messages.contains(&text_str) {
                messages.push(text_str);
            }
        } else if kind == "B" && !text.is_empty() {
            buttons.push(text.to_string());
        }
    }
    if buttons.is_empty() {
        return None;
    }
    Some(LiveDialog {
        message: messages.join(" "),
        buttons,
    })
}

fn ax_role(node: &Value) -> String {
    node.get("role")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase()
        .replace([' ', '-'], "")
}

fn walk_tree<'a>(node: &'a Value, out: &mut Vec<&'a Value>) {
    out.push(node);
    if let Some(children) = node.get("children").and_then(Value::as_array) {
        for child in children {
            walk_tree(child, out);
        }
    }
}

fn node_text(node: &Value) -> String {
    let from_name = node
        .get("name")
        .filter(|v| !v.is_null())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if let Some(text) = from_name {
        return text.to_string();
    }
    match node.get("value") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(other) => other.to_string(),
    }
}

pub fn find_ref(tree: &Value, name: &str, role: Option<&str>) -> Option<String> {
    let mut nodes = Vec::new();
    walk_tree(tree, &mut nodes);
    for node in nodes {
        let node_name = node.get("name").and_then(Value::as_str);
        let ref_id = node
            .get("ref_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let role_ok = match role {
            None => true,
            Some(wanted) => ax_role(node) == wanted,
        };
        if node_name == Some(name)
            && role_ok
            && let Some(id) = ref_id
        {
            return Some(id.to_string());
        }
    }
    None
}

pub fn parse_accessibility_dialog(tree: &Value) -> Option<LiveDialog> {
    let mut nodes = Vec::new();
    walk_tree(tree, &mut nodes);
    let mut messages: Vec<String> = Vec::new();
    let mut buttons: Vec<String> = Vec::new();
    for node in nodes {
        let role = ax_role(node);
        let text = node_text(node);
        if role == "statictext" && !text.is_empty() && !messages.contains(&text) {
            messages.push(text);
        } else if role == "button" && !text.is_empty() {
            buttons.push(text);
        }
    }
    if buttons.is_empty() {
        return None;
    }
    Some(LiveDialog {
        message: messages.join(" "),
        buttons,
    })
}

pub fn snapshot_tree(surface: &str) -> Result<Value, String> {
    let data = macos::agent_desktop(&[
        "snapshot",
        "--app",
        PROCESS_NAME,
        "--surface",
        surface,
        "--compact",
    ])?;
    data.get("tree")
        .cloned()
        .ok_or_else(|| "agent-desktop snapshot missing tree".to_string())
}

fn read_dialog_accessibility() -> Option<LiveDialog> {
    for surface in AX_DIALOG_SURFACES {
        if let Ok(tree) = snapshot_tree(surface)
            && let Some(dialog) = parse_accessibility_dialog(&tree)
        {
            return Some(dialog);
        }
    }
    None
}

fn click_button_accessibility(label: &str) -> Result<(), Stop> {
    for surface in AX_DIALOG_SURFACES {
        if let Ok(tree) = snapshot_tree(surface)
            && let Some(ref_id) = find_ref(&tree, label, Some("button"))
        {
            return match macos::agent_desktop(&["click", &ref_id]) {
                Ok(_) => Ok(()),
                Err(message) => Err(click_failed(label, &message)),
            };
        }
    }
    Err(click_failed(
        label,
        &format!(
            "Live dialog button {} not found through Accessibility",
            pystr::repr_str(label)
        ),
    ))
}

fn click_failed(label: &str, detail: &str) -> Stop {
    AppError::with_code(
        "INTERNAL_ERROR",
        format!(
            "Could not click {} in Live's dialog: {detail}",
            pystr::repr_str(label)
        ),
        Some("Answer the dialog in Live.".to_string()),
        ExitCode::ExecutionFailed,
        None,
    )
    .into()
}

fn map_osa_error(
    err: &OsaError,
    script_error_message: impl FnOnce(&str) -> String,
    script_error_hint: &str,
) -> Stop {
    match err {
        OsaError::NotFound(program) => AppError::with_code(
            "CONFIG_INVALID",
            format!("{} was not found", pystr::repr_str(program)),
            Some(format!("Install {program} or put it on PATH, then retry.")),
            ExitCode::ConfigInvalid,
            None,
        )
        .into(),
        OsaError::Timeout(duration) => AppError::with_code(
            "TIMEOUT",
            format!("'osascript' did not finish within {}s", duration.as_secs()),
            Some(
                "Live may still be working or waiting on a dialog. Check its window, then retry."
                    .to_string(),
            ),
            ExitCode::Timeout,
            None,
        )
        .into(),
        OsaError::Failed(message) => AppError::with_code(
            "INTERNAL_ERROR",
            script_error_message(message),
            Some(script_error_hint.to_string()),
            ExitCode::ExecutionFailed,
            None,
        )
        .into(),
    }
}

pub(crate) fn read_error(err: &OsaError) -> Stop {
    map_osa_error(
        err,
        |message| format!("Could not read Live's window: {message}"),
        "Check that Live is running and the terminal has Accessibility permission.",
    )
}

fn click_error(label: &str, err: &OsaError) -> Stop {
    map_osa_error(
        err,
        |message| {
            format!(
                "Could not click {} in Live's dialog: {message}",
                pystr::repr_str(label)
            )
        },
        "Answer the dialog in Live.",
    )
}

pub fn read_live_dialog_strict() -> Result<Option<LiveDialog>, Stop> {
    if !macos::is_macos() {
        return Ok(None);
    }
    match macos::osascript(READ_SCRIPT, Duration::from_secs(15)) {
        Ok(output) => Ok(parse_dialog(&output)),
        Err(err @ OsaError::Failed(_)) if err.is_assistive_denied() => {
            Ok(read_dialog_accessibility())
        }
        Err(err) => Err(read_error(&err)),
    }
}

pub fn read_live_dialog() -> Option<LiveDialog> {
    read_live_dialog_strict().ok().flatten()
}

pub fn click_button(label: &str) -> Result<(), Stop> {
    let escaped = escape_applescript_string(label);
    let script = format!(
        "tell application \"System Events\" to tell process \"{PROCESS_NAME}\" to click \
         (first button of group 1 of {FRONT_WINDOW} whose description is \"{escaped}\")"
    );
    match macos::osascript(&script, Duration::from_secs(15)) {
        Ok(_) => Ok(()),
        Err(err) if err.is_assistive_denied() => click_button_accessibility(label),
        Err(err) => Err(click_error(label, &err)),
    }
}

pub fn click_recover(recover: bool, dismiss_ok: bool) -> Result<bool, Stop> {
    let Some(dialog) = read_live_dialog() else {
        return Ok(false);
    };
    let label = if dialog.is_recovery() {
        dialog
            .buttons
            .iter()
            .find(|b| RECOVER_BUTTON_LABELS.contains(&b.to_lowercase().as_str()) == recover)
            .cloned()
    } else if dismiss_ok && dialog.buttons.len() == 1 {
        Some(dialog.buttons[0].clone())
    } else {
        None
    };
    let Some(label) = label else {
        return Ok(false);
    };
    click_button(&label)?;
    Ok(true)
}

const UNSAVED_WORDS: [&str; 3] = ["save changes", "변경 사항을 저장", "변경사항을 저장"];
const DISMISS_WORDS: [&str; 12] = [
    "could not be found",
    "could not be loaded",
    "missing",
    "audio device",
    "audio is disabled",
    "sample rate",
    "찾을 수 없",
    "불러올 수 없",
    "로드할 수 없",
    "오디오 장치",
    "샘플 레이트",
    "샘플레이트",
];

const SAVE_BUTTONS: [&str; 4] = ["yes", "save", "예", "저장"];
const DISCARD_BUTTONS: [&str; 6] = [
    "no",
    "don't save",
    "don\u{2019}t save",
    "아니요",
    "아니오",
    "저장 안 함",
];
const DISMISS_BUTTONS: [&str; 6] = ["ok", "close", "skip", "확인", "닫기", "건너뛰기"];

pub fn dialog_kind(dialog: &LiveDialog) -> Option<&'static str> {
    let text = dialog.message.to_lowercase();
    if UNSAVED_WORDS.iter().any(|w| text.contains(w)) {
        return Some("unsaved");
    }
    if RECOVER_MESSAGE_WORDS.iter().any(|w| text.contains(w)) {
        return if dialog.is_recovery() {
            Some("recovery")
        } else {
            None
        };
    }
    if DISMISS_WORDS.iter().any(|w| text.contains(w)) {
        return Some("dismiss");
    }
    None
}

pub fn choose_button(dialog: &LiveDialog, recover: Option<bool>, unsaved: &str) -> Option<String> {
    let kind = dialog_kind(dialog);
    match kind {
        Some("recovery") => match recover {
            None => None,
            Some(want) => dialog
                .buttons
                .iter()
                .find(|b| RECOVER_BUTTON_LABELS.contains(&b.to_lowercase().as_str()) == want)
                .cloned(),
        },
        Some("unsaved") => {
            if unsaved == "fail" {
                None
            } else {
                let allowed: &[&str] = match unsaved {
                    "save" => &SAVE_BUTTONS,
                    "discard" => &DISCARD_BUTTONS,
                    _ => &[],
                };
                dialog
                    .buttons
                    .iter()
                    .find(|b| allowed.contains(&b.to_lowercase().as_str()))
                    .cloned()
            }
        }
        Some("dismiss") => dialog
            .buttons
            .iter()
            .find(|b| DISMISS_BUTTONS.contains(&b.to_lowercase().as_str()))
            .cloned(),
        _ => {
            if dialog.buttons.len() == 1 {
                Some(dialog.buttons[0].clone())
            } else {
                None
            }
        }
    }
}

fn same_failed_dialog(last: &Map<String, Value>, entry: &Map<String, Value>) -> bool {
    last.contains_key("click_error")
        && last.len() <= 4
        && last
            .keys()
            .all(|k| matches!(k.as_str(), "text" | "buttons" | "clicked" | "click_error"))
        && last.get("text") == entry.get("text")
        && last.get("buttons") == entry.get("buttons")
        && last.get("clicked") == entry.get("clicked")
}

pub fn answer_dialog_with<R, C>(
    handled: &mut Vec<Map<String, Value>>,
    recover: Option<bool>,
    unsaved: &str,
    mut read: R,
    mut click: C,
) -> Result<bool, Stop>
where
    R: FnMut() -> Result<Option<LiveDialog>, Stop>,
    C: FnMut(&str) -> Result<(), Stop>,
{
    let Some(dialog) = read()? else {
        return Ok(false);
    };
    let Some(label) = choose_button(&dialog, recover, unsaved) else {
        let kind = dialog_kind(&dialog);
        let unsaved_prompt = kind == Some("unsaved");
        let msg_repr = pystr::repr_str(&dialog.message);
        let btns_repr = py_repr_str_list(&dialog.buttons);
        let message = if unsaved_prompt {
            format!("Live asks to save changes: {msg_repr} {btns_repr}")
        } else {
            format!("Live shows a dialog with no automatic answer: {msg_repr} {btns_repr}")
        };
        let hint = if unsaved_prompt {
            "Pass --unsaved save or --unsaved discard, or answer it in Live."
        } else if kind == Some("recovery") {
            "Pass --recover to restore the unsaved work or the subcommand's own --yes to decline it, or answer it in Live."
        } else {
            "Answer the dialog in Live, then retry."
        };
        let details = output::object(json!({
            "dialog": {
                "text": dialog.message,
                "buttons": dialog.buttons,
            },
            "handled": Value::Array(handled.iter().cloned().map(Value::Object).collect()),
        }));
        return Err(AppError::with_code(
            "CONFIRMATION_REQUIRED",
            message,
            Some(hint.to_string()),
            ExitCode::ExecutionFailed,
            Some(details),
        )
        .into());
    };
    let entry = output::object(json!({
        "text": dialog.message,
        "buttons": dialog.buttons,
        "clicked": label,
    }));
    if handled
        .last()
        .is_some_and(|last| same_failed_dialog(last, &entry))
    {
        handled.pop(); // the same dialog again after a failed click
    }
    // Recorded first: a click can fail after it closed the dialog.
    handled.push(entry);
    match click(&label) {
        Ok(()) => Ok(true),
        Err(Stop::Error(err)) => {
            if let Some(last) = handled.last_mut() {
                last.insert(
                    "click_error".to_string(),
                    Value::String(err.message.clone()),
                );
            }
            Err(Stop::Error(err))
        }
        Err(other) => Err(other),
    }
}

pub fn answer_dialog(
    handled: &mut Vec<Map<String, Value>>,
    recover: Option<bool>,
    unsaved: &str,
) -> Result<bool, Stop> {
    answer_dialog_with(
        handled,
        recover,
        unsaved,
        read_live_dialog_strict,
        click_button,
    )
}

pub fn handle_dialogs_with<R, C>(
    mut done: impl FnMut() -> Result<bool, Stop>,
    timeout_secs: f64,
    recover: Option<bool>,
    unsaved: &str,
    handled: &mut Vec<Map<String, Value>>,
    mut read: R,
    mut click: C,
) -> Result<bool, Stop>
where
    R: FnMut() -> Result<Option<LiveDialog>, Stop>,
    C: FnMut(&str) -> Result<(), Stop>,
{
    let deadline = Instant::now() + Duration::from_secs_f64(timeout_secs.max(0.0));
    loop {
        let mut failure: Option<Stop> = None;
        let mut answered = false;
        match answer_dialog_with(handled, recover, unsaved, &mut read, &mut click) {
            Ok(value) => answered = value,
            Err(Stop::Error(err)) if err.code == "CONFIRMATION_REQUIRED" => {
                return Err(Stop::Error(err));
            }
            Err(other) => failure = Some(other),
        }
        if !answered {
            match done() {
                Ok(true) => return Ok(true),
                Ok(false) => {}
                Err(Stop::Error(err)) if err.code == "CONFIG_INVALID" => {
                    return Err(Stop::Error(err));
                }
                Err(other) => failure = Some(other),
            }
        }
        if Instant::now() >= deadline {
            return match failure {
                Some(err) => Err(err),
                None => Ok(false),
            };
        }
        thread::sleep(Duration::from_millis(500));
    }
}

pub fn handle_dialogs(
    done: impl FnMut() -> Result<bool, Stop>,
    timeout_secs: f64,
    recover: Option<bool>,
    unsaved: &str,
    handled: &mut Vec<Map<String, Value>>,
) -> Result<bool, Stop> {
    handle_dialogs_with(
        done,
        timeout_secs,
        recover,
        unsaved,
        handled,
        read_live_dialog_strict,
        click_button,
    )
}

pub fn wait_and_recover(
    wait_seconds: f64,
    follow_up: f64,
    recover: bool,
    dismiss_ok: bool,
) -> Result<bool, Stop> {
    let max_clicks = 3_usize;
    let interval = 1.0_f64;
    let mut limit = wait_seconds;
    let mut waited = 0.0_f64;
    let mut clicks = 0_usize;

    loop {
        if clicks < max_clicks && click_recover(recover, dismiss_ok)? {
            clicks += 1;
            limit = waited + follow_up;
        }
        if waited >= limit {
            return Ok(clicks > 0);
        }
        thread::sleep(Duration::from_secs_f64(interval));
        waited += interval;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_reading_skips_floating_plugin_windows() {
        assert!(READ_SCRIPT.contains(FRONT_WINDOW));
        assert!(!READ_SCRIPT.contains("window 1"));
    }

    const RECOVERY: &str = "T|Live unexpectedly quit while you were working on the Live Set. Recover your work?\nB|No\nB|Yes\n";

    #[test]
    fn parse_dialog_reads_message_and_buttons() {
        let dialog = parse_dialog(RECOVERY).unwrap();
        assert_eq!(dialog.buttons, vec!["No", "Yes"]);
        assert!(dialog.is_recovery());

        assert!(parse_dialog("").is_none());
        assert!(parse_dialog("T|just text\n").is_none());

        let non_rec = LiveDialog {
            message: "Save changes?".to_string(),
            buttons: vec!["No".to_string(), "Yes".to_string()],
        };
        assert!(!non_rec.is_recovery());
    }

    #[test]
    fn escape_applescript_string_escapes_backslash_and_quotes() {
        assert_eq!(escape_applescript_string(r#"a"b\c"#), r#"a\"b\\c"#);
        assert_eq!(escape_applescript_string("a\r\nb"), r"a\r\nb");
    }

    #[test]
    fn choose_button_follows_policy_table() {
        type PolicyCase<'a> = (&'a str, &'a [&'a str], bool, &'a str, Option<&'a str>);
        let cases: &[PolicyCase<'_>] = &[
            ("Audio is disabled.", &["OK"], false, "fail", Some("OK")),
            (
                "Something new happened.",
                &["Close"],
                false,
                "fail",
                Some("Close"),
            ),
            (
                "LIVE UNEXPECTEDLY QUIT. Recover your work?",
                &["No", "Yes"],
                false,
                "fail",
                Some("No"),
            ),
            (
                "Live unexpectedly quit. Recover your work?",
                &["No", "Yes"],
                true,
                "fail",
                Some("Yes"),
            ),
            (
                "작업을 복구하시겠습니까?",
                &["아니요", "예"],
                false,
                "fail",
                Some("아니요"),
            ),
            (
                "Save changes to 'Idea' before closing?",
                &["Yes", "No", "Cancel"],
                false,
                "fail",
                None,
            ),
            (
                "Save changes to 'Recovered Vocals'?",
                &["Yes", "No", "Cancel"],
                false,
                "fail",
                None,
            ),
            (
                "Save changes to 'Idea'?",
                &["Yes", "No", "Cancel"],
                false,
                "save",
                Some("Yes"),
            ),
            (
                "Save changes to 'Idea'?",
                &["Yes", "No", "Cancel"],
                false,
                "discard",
                Some("No"),
            ),
            (
                "변경 사항을 저장하시겠습니까?",
                &["예", "아니요", "취소"],
                false,
                "discard",
                Some("아니요"),
            ),
            (
                "The plug-in 'Serum' could not be loaded.",
                &["Skip", "Retry"],
                false,
                "fail",
                Some("Skip"),
            ),
            (
                "Some media files are missing.",
                &["Locate", "OK"],
                false,
                "fail",
                Some("OK"),
            ),
            (
                "The audio device sample rate changed.",
                &["Retry", "Quit"],
                false,
                "fail",
                None,
            ),
            (
                "Replace the existing file?",
                &["Replace", "Cancel"],
                false,
                "fail",
                None,
            ),
        ];

        for &(msg, btns, recover, unsaved, expected) in cases {
            let dialog = LiveDialog {
                message: msg.to_string(),
                buttons: btns.iter().map(|s| (*s).to_string()).collect(),
            };
            assert_eq!(
                choose_button(&dialog, Some(recover), unsaved).as_deref(),
                expected,
                "{msg}"
            );
        }
    }

    #[test]
    fn recovery_dialog_is_left_alone_when_recover_is_none() {
        let dialog = LiveDialog {
            message: "Live unexpectedly quit. Recover your work?".to_string(),
            buttons: vec!["No".to_string(), "Yes".to_string()],
        };
        assert_eq!(choose_button(&dialog, None, "discard"), None);
        assert_eq!(
            choose_button(&dialog, Some(false), "discard").as_deref(),
            Some("No")
        );
        assert_eq!(
            choose_button(&dialog, Some(true), "discard").as_deref(),
            Some("Yes")
        );
    }

    #[test]
    fn answer_dialog_records_the_entry_before_clicking_and_keeps_click_errors() {
        let mut handled: Vec<Map<String, Value>> = Vec::new();
        let err = answer_dialog_with(
            &mut handled,
            Some(false),
            "fail",
            || {
                Ok(Some(LiveDialog {
                    message: "Audio is disabled".to_string(),
                    buttons: vec!["OK".to_string()],
                }))
            },
            |_label| {
                Err(AppError::with_code("TIMEOUT", "slow", None, ExitCode::Timeout, None).into())
            },
        )
        .expect_err("expected click failure");
        assert!(matches!(err, Stop::Error(_)));
        assert_eq!(
            handled,
            vec![output::object(json!({
                "text": "Audio is disabled",
                "buttons": ["OK"],
                "clicked": "OK",
                "click_error": "slow",
            }))]
        );
    }

    #[test]
    fn answer_dialog_replaces_the_same_failed_dialog_once() {
        let mut handled: Vec<Map<String, Value>> = vec![output::object(json!({
            "text": "Audio is disabled",
            "buttons": ["OK"],
            "clicked": "OK",
            "click_error": "slow",
        }))];
        let mut reads = 0;
        let result = answer_dialog_with(
            &mut handled,
            Some(false),
            "fail",
            || {
                reads += 1;
                Ok(Some(LiveDialog {
                    message: "Audio is disabled".to_string(),
                    buttons: vec!["OK".to_string()],
                }))
            },
            |_label| Ok(()),
        )
        .ok()
        .unwrap();
        assert!(result);
        assert_eq!(reads, 1);
        assert_eq!(
            handled,
            vec![output::object(json!({
                "text": "Audio is disabled",
                "buttons": ["OK"],
                "clicked": "OK",
            }))]
        );
    }

    #[test]
    fn handle_dialogs_keeps_a_click_failure_until_the_dialog_closes() {
        use std::cell::Cell;
        let mut handled: Vec<Map<String, Value>> = Vec::new();
        let shown = Cell::new(true);
        let mut attempts = 0;
        let done = handle_dialogs_with(
            || Ok(true),
            60.0,
            Some(false),
            "fail",
            &mut handled,
            || {
                if shown.replace(false) {
                    Ok(Some(LiveDialog {
                        message: "Audio is disabled".to_string(),
                        buttons: vec!["OK".to_string()],
                    }))
                } else {
                    Ok(None)
                }
            },
            |_label| {
                attempts += 1;
                shown.set(false);
                Err(AppError::with_code("TIMEOUT", "slow", None, ExitCode::Timeout, None).into())
            },
        )
        .ok()
        .unwrap();
        assert!(done);
        assert_eq!(attempts, 1);
        assert_eq!(
            handled,
            vec![output::object(json!({
                "text": "Audio is disabled",
                "buttons": ["OK"],
                "clicked": "OK",
                "click_error": "slow",
            }))]
        );
    }

    #[test]
    fn accessibility_tree_parsing_finds_dialog_and_ref() {
        let tree = json!({
            "role": "sheet",
            "children": [
                {"role": "static text", "name": "Recover your work?"},
                {"role": "button", "name": "Yes", "ref_id": "btn-1"},
                {"role": "button", "name": "No", "ref_id": "btn-2"}
            ]
        });
        let dialog = parse_accessibility_dialog(&tree).unwrap();
        assert_eq!(dialog.message, "Recover your work?");
        assert_eq!(dialog.buttons, vec!["Yes", "No"]);
        assert_eq!(
            find_ref(&tree, "Yes", Some("button")).as_deref(),
            Some("btn-1")
        );
    }

    #[test]
    fn click_error_mapping_matches_python() {
        let missing = click_error("OK", &OsaError::NotFound("osascript".to_string()));
        let Stop::Error(err) = missing else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "CONFIG_INVALID");
        assert_eq!(err.exit_code, ExitCode::ConfigInvalid);
        assert_eq!(err.message, "'osascript' was not found");
        assert_eq!(
            err.hint.as_deref(),
            Some("Install osascript or put it on PATH, then retry.")
        );

        let timeout = click_error("OK", &OsaError::Timeout(Duration::from_secs(15)));
        let Stop::Error(err) = timeout else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "TIMEOUT");
        assert_eq!(err.exit_code, ExitCode::Timeout);
        assert_eq!(err.message, "'osascript' did not finish within 15s");
        assert_eq!(
            err.hint.as_deref(),
            Some("Live may still be working or waiting on a dialog. Check its window, then retry.")
        );

        let failed = click_error("OK", &OsaError::Failed("Live got an error".to_string()));
        let Stop::Error(err) = failed else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INTERNAL_ERROR");
        assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
        assert_eq!(
            err.message,
            "Could not click 'OK' in Live's dialog: Live got an error"
        );
        assert_eq!(err.hint.as_deref(), Some("Answer the dialog in Live."));
    }

    #[test]
    fn read_error_mapping_distinguishes_missing_helper_and_timeout() {
        let missing = read_error(&OsaError::NotFound("osascript".to_string()));
        let Stop::Error(err) = missing else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "CONFIG_INVALID");
        assert_eq!(err.exit_code, ExitCode::ConfigInvalid);
        assert_eq!(err.message, "'osascript' was not found");
        assert_eq!(
            err.hint.as_deref(),
            Some("Install osascript or put it on PATH, then retry.")
        );

        let timeout = read_error(&OsaError::Timeout(Duration::from_secs(15)));
        let Stop::Error(err) = timeout else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "TIMEOUT");
        assert_eq!(err.exit_code, ExitCode::Timeout);
        assert_eq!(err.message, "'osascript' did not finish within 15s");
        assert_eq!(
            err.hint.as_deref(),
            Some("Live may still be working or waiting on a dialog. Check its window, then retry.")
        );

        let failed = read_error(&OsaError::Failed("Live got an error".to_string()));
        let Stop::Error(err) = failed else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "INTERNAL_ERROR");
        assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
        assert_eq!(
            err.message,
            "Could not read Live's window: Live got an error"
        );
        assert_eq!(
            err.hint.as_deref(),
            Some("Check that Live is running and the terminal has Accessibility permission.")
        );
    }

    #[test]
    fn handle_dialogs_fails_fast_when_the_dialog_check_reports_config_invalid() {
        let mut handled: Vec<Map<String, Value>> = Vec::new();
        let mut reads = 0;
        let stop = handle_dialogs_with(
            || Err(read_error(&OsaError::NotFound("osascript".to_string()))),
            60.0,
            Some(false),
            "fail",
            &mut handled,
            || {
                reads += 1;
                Ok(None)
            },
            |_| Ok(()),
        )
        .expect_err("expected config error");
        let Stop::Error(err) = stop else {
            panic!("expected Stop::Error");
        };
        assert_eq!(err.code, "CONFIG_INVALID");
        assert_eq!(err.exit_code, ExitCode::ConfigInvalid);
        assert_eq!(reads, 1);
    }
}
