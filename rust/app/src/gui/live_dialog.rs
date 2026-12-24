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

const READ_SCRIPT: &str = r#"
tell application "System Events"
  if not (exists process "Live") then return ""
  tell process "Live"
    if (count of windows) is 0 then return ""
    set g to missing value
    try
      set g to group 1 of window 1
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
            && macos::agent_desktop(&["click", &ref_id]).is_ok()
        {
            return Ok(());
        }
    }
    Err(Stop::Fallback)
}

pub fn read_live_dialog() -> Option<LiveDialog> {
    if !macos::is_macos() {
        return None;
    }
    match macos::osascript(READ_SCRIPT, Duration::from_secs(15)) {
        Ok(output) => parse_dialog(&output),
        Err(err @ OsaError::Failed(_)) if err.is_assistive_denied() => read_dialog_accessibility(),
        Err(_) => None,
    }
}

pub fn click_button(label: &str) -> Result<(), Stop> {
    let escaped = escape_applescript_string(label);
    let script = format!(
        "tell application \"System Events\" to tell process \"{PROCESS_NAME}\" to click \
         (first button of group 1 of window 1 whose description is \"{escaped}\")"
    );
    match macos::osascript(&script, Duration::from_secs(15)) {
        Ok(_) => Ok(()),
        Err(err) if err.is_assistive_denied() => click_button_accessibility(label),
        // Uncaught OSError / TimeoutExpired in Python propagates to execute_command (exit 99).
        Err(_) => Err(Stop::Fallback),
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

pub fn choose_button(dialog: &LiveDialog, recover: bool, unsaved: &str) -> Option<String> {
    let kind = dialog_kind(dialog);
    match kind {
        Some("recovery") => dialog
            .buttons
            .iter()
            .find(|b| RECOVER_BUTTON_LABELS.contains(&b.to_lowercase().as_str()) == recover)
            .cloned(),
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

pub fn answer_dialog(
    handled: &mut Vec<Map<String, Value>>,
    recover: bool,
    unsaved: &str,
) -> Result<bool, Stop> {
    let Some(dialog) = read_live_dialog() else {
        return Ok(false);
    };
    let Some(label) = choose_button(&dialog, recover, unsaved) else {
        let unsaved_prompt = dialog_kind(&dialog) == Some("unsaved");
        let msg_repr = pystr::repr_str(&dialog.message);
        let btns_repr = py_repr_str_list(&dialog.buttons);
        let message = if unsaved_prompt {
            format!("Live asks to save changes: {msg_repr} {btns_repr}")
        } else {
            format!("Live shows a dialog with no automatic answer: {msg_repr} {btns_repr}")
        };
        let hint = if unsaved_prompt {
            "Pass --unsaved save or --unsaved discard, or answer it in Live."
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
    click_button(&label)?;
    handled.push(output::object(json!({
        "text": dialog.message,
        "buttons": dialog.buttons,
        "clicked": label,
    })));
    Ok(true)
}

pub fn handle_dialogs(
    mut done: impl FnMut() -> Result<bool, Stop>,
    timeout_secs: f64,
    recover: bool,
    unsaved: &str,
    handled: &mut Vec<Map<String, Value>>,
) -> Result<bool, Stop> {
    let deadline = Instant::now() + Duration::from_secs_f64(timeout_secs.max(0.0));
    loop {
        let answered = answer_dialog(handled, recover, unsaved)?;
        if !answered && done()? {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(500));
    }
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
                choose_button(&dialog, recover, unsaved).as_deref(),
                expected,
                "{msg}"
            );
        }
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
}
