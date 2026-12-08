//! Open or toggle a device's plug-in window (macOS only),
//! mirroring `src/ableton_cli/plugin_window.py`.

use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::macos::{self, WindowInfo};
use crate::gui::unsupported_os_error;
use crate::output;
use crate::pystr;
use crate::remote::call;

const POLL_MS: u64 = 250;
const POLL_ATTEMPTS: usize = 16;

const PRESS_SCRIPT_PREFIX: &str = r#"
tell application "System Events" to tell process "Live"
  repeat with w in windows
    -- fetch the list once: looping over the expression itself hands out unusable references
    set els to entire contents of w
    repeat with r in els
      set e to contents of r
      try
        if (value of attribute "AXIdentifier" of e) is ""#;

const PRESS_SCRIPT_SUFFIX: &str = r#"" then
          if ((value of e) as text) is "1" then return "open"
          perform action "AXPress" of e
          return "pressed"
        end if
      end try
    end repeat
  end repeat
  return ""
end tell
"#;

pub fn is_plugin_window_open(windows: &[WindowInfo], device: &str) -> bool {
    let needle = pystr::casefold(device);
    windows
        .iter()
        .any(|w| pystr::casefold(&w.title).contains(&needle))
}

pub fn toggle_plugin_window(device: &str, app: &str) -> Result<Map<String, Value>, Stop> {
    if !macos::is_macos() {
        return Err(unsupported_os_error(
            format!(
                "plug-in window toggling is not implemented on {}",
                std::env::consts::OS
            ),
            "Run the command on macOS.",
        )
        .into());
    }

    let open_before = is_plugin_window_open(&macos::list_onscreen_windows(), device);
    macos::open_app(app)?;
    thread::sleep(Duration::from_millis(500));
    macos::post_command_option_p();

    let mut open_after = open_before;
    for _ in 0..POLL_ATTEMPTS {
        thread::sleep(Duration::from_millis(POLL_MS));
        open_after = is_plugin_window_open(&macos::list_onscreen_windows(), device);
        if open_after != open_before {
            break;
        }
    }

    if open_after == open_before {
        let details = output::object(json!({ "open": open_before }));
        return Err(AppError::with_code(
            "INTERNAL_ERROR",
            format!(
                "plug-in window for {} did not change state",
                pystr::repr_str(device)
            ),
            Some(
                "If the window was never opened in this Live session, run 'plugin-window open \
                 --track-index T --device-index D' first: Command+Option+P only shows or hides \
                 plug-in windows Live already made. Select the device in Live first. Allow the \
                 terminal app under System Settings > Privacy & Security > Accessibility, and \
                 grant Screen Recording."
                    .to_string(),
            ),
            ExitCode::ExecutionFailed,
            Some(details),
        )
        .into());
    }

    Ok(output::object(json!({
        "device": device,
        "open_before": open_before,
        "open_after": open_after,
        "changed": true,
    })))
}

pub fn open_plugin_window(
    client: &mut AbletonClient,
    track: i64,
    device: i64,
    app: &str,
) -> Result<Map<String, Value>, Stop> {
    if !macos::is_macos() {
        return Err(unsupported_os_error(
            format!(
                "plug-in window opening is not implemented on {}",
                std::env::consts::OS
            ),
            "Run the command on macOS.",
        )
        .into());
    }

    call(client, "view_show", json!({ "view": "detail_device" }))?;
    call(
        client,
        "view_select",
        json!({
            "track_ref": { "mode": "index", "index": track },
            "scene": Value::Null,
            "clip": Value::Null,
            "device_ref": { "mode": "index", "index": device },
        }),
    )?;

    macos::open_app(app)?;
    thread::sleep(Duration::from_millis(500));

    let identifier = format!("TrackView.Device[{device}].TitleBar.PluginEdit");
    let script = format!("{PRESS_SCRIPT_PREFIX}{identifier}{PRESS_SCRIPT_SUFFIX}");
    let (outcome, cause) = match macos::osascript(&script, Duration::from_secs(60)) {
        Ok(out) => (
            out.trim().to_string(),
            "no accessibility element with that identifier".to_string(),
        ),
        Err(err) => (String::new(), err.message().to_string()),
    };

    if outcome != "pressed" && outcome != "open" {
        let details = output::object(json!({
            "ax_identifier": identifier,
            "cause": cause,
        }));
        return Err(AppError::with_code(
            "INTERNAL_ERROR",
            format!(
                "could not press the plug-in window button of device {device} on track {track}"
            ),
            Some(
                "Live now shows the device selected in Detail View. Remaining manual step: \
                 click the wrench (Show/Hide Plug-In Window) in the device title bar. To automate \
                 it, allow the terminal app under System Settings > Privacy & Security > \
                 Accessibility."
                    .to_string(),
            ),
            ExitCode::ExecutionFailed,
            Some(details),
        )
        .into());
    }

    Ok(output::object(json!({
        "track_index": track,
        "device_index": device,
        "pressed": outcome == "pressed",
        "already_open": outcome == "open",
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_plugin_window_open_matches_case_insensitively() {
        let windows = vec![WindowInfo {
            owner: "Live".to_string(),
            title: "Silk/5-Audio".to_string(),
            number: 1,
            x: 0,
            y: 0,
            width: 600,
            height: 400,
        }];
        assert!(is_plugin_window_open(&windows, "silk"));
        assert!(!is_plugin_window_open(&windows, "Serum"));
    }
}
