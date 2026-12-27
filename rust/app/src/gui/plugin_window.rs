//! Open or toggle a device's plug-in window (macOS only),
//! mirroring `src/ableton_cli/plugin_window.py`.

use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::live_ax::{focus_lost, keys_script, run};
use crate::gui::macos::{self, WindowInfo};
use crate::gui::unsupported_os_error;
use crate::output;
use crate::pystr;
use crate::remote::call;

const POLL_MS: u64 = 250;
const POLL_ATTEMPTS: usize = 16;
/// How long Live gets to show its plug-in windows again after coming to the front.
const REAPPEAR_ATTEMPTS: usize = 4;
const TOGGLE_KEY: &str = "35 using {command down, option down}"; // P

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
          set was_on to ((value of e) as text) is "1"
          perform action "AXPress" of e
          if was_on then return "pressed_on"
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

fn wait_plugin_window_open(device: &str) -> bool {
    (0..POLL_ATTEMPTS).any(|_| {
        thread::sleep(Duration::from_millis(POLL_MS));
        is_plugin_window_open(&macos::list_onscreen_windows(), device)
    })
}

/// Make the window open: `Ok(true)` if it already was, `Ok(false)` after pressing, `Err(cause)`.
fn ensure_window_open(
    is_open: &mut dyn FnMut() -> bool,
    wait_open: &mut dyn FnMut() -> bool,
    press: &mut dyn FnMut() -> Result<String, String>,
) -> Result<bool, String> {
    if is_open() {
        return Ok(true);
    }
    let mut outcome = press()?;
    // The wrench stays on while Command+Option+P hides the window, so that press turned it
    // off; press again unless it showed the window after all.
    if outcome == "pressed_on" && !wait_open() {
        outcome = press()?;
    }
    if outcome == "pressed" || outcome == "pressed_on" {
        Ok(false)
    } else {
        Err("no accessibility element with that identifier".to_string())
    }
}

/// Whether the window was open before and after the shortcut. Live hides plug-in windows while
/// another app is in front, so `activate` comes before the first look.
fn toggle_window(
    activate: &mut dyn FnMut() -> Result<(), Stop>,
    is_open: &mut dyn FnMut() -> bool,
    press: &mut dyn FnMut() -> Result<(), Stop>,
) -> Result<(bool, bool), Stop> {
    activate()?;
    let open_before = (0..REAPPEAR_ATTEMPTS).any(|_| is_open());
    press()?;
    let changed = (0..POLL_ATTEMPTS).any(|_| is_open() != open_before);
    Ok((open_before, open_before != changed))
}

fn toggle_outcome(output: &str) -> Result<(), Stop> {
    if output == "sent" {
        return Ok(());
    }
    Err(focus_lost(
        "Live",
        "The plug-in window was not toggled. Retry and leave Live in front.",
    ))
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

    let (open_before, open_after) = toggle_window(
        &mut || {
            macos::open_app(app)?;
            thread::sleep(Duration::from_millis(500));
            Ok(())
        },
        &mut || {
            thread::sleep(Duration::from_millis(POLL_MS));
            is_plugin_window_open(&macos::list_onscreen_windows(), device)
        },
        &mut || toggle_outcome(&run(&keys_script(&[TOGGLE_KEY]))?),
    )?;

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

    let params = call(
        client,
        "device_parameters_list",
        json!({
            "track_ref": { "mode": "index", "index": track },
            "device_ref": { "mode": "index", "index": device },
        }),
    )?;
    let name = params
        .get("device_name")
        .and_then(Value::as_str)
        .ok_or(Stop::Fallback)?
        .to_string();
    // Live titles a plug-in window "<device>/<track>"; the track tells instances apart.
    let tracks = call(client, "tracks_list", json!({}))?;
    let track_name = usize::try_from(track)
        .ok()
        .and_then(|i| {
            tracks
                .get("tracks")?
                .as_array()?
                .get(i)?
                .get("name")?
                .as_str()
        })
        .ok_or(Stop::Fallback)?;
    let title = format!("{name}/{track_name}");

    macos::open_app(app)?;
    thread::sleep(Duration::from_millis(500));

    let identifier = format!("TrackView.Device[{device}].TitleBar.PluginEdit");
    let script = format!("{PRESS_SCRIPT_PREFIX}{identifier}{PRESS_SCRIPT_SUFFIX}");
    // Read windows with Live in front: Live hides plug-in windows while another app is.
    let outcome = ensure_window_open(
        &mut || is_plugin_window_open(&macos::list_onscreen_windows(), &title),
        &mut || wait_plugin_window_open(&title),
        &mut || {
            macos::osascript(&script, Duration::from_secs(60))
                .map(|out| out.trim().to_string())
                .map_err(|err| err.message().to_string())
        },
    );

    let already_open = match outcome {
        Ok(already_open) => already_open,
        Err(cause) => {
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
    };

    Ok(output::object(json!({
        "track_index": track,
        "device_index": device,
        "pressed": !already_open,
        "already_open": already_open,
    })))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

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
            takes_clicks: true,
        }];
        assert!(is_plugin_window_open(&windows, "silk"));
        assert!(!is_plugin_window_open(&windows, "Serum"));
        // `open` matches "<device>/<track>", so the same plug-in on another track does not count.
        assert!(is_plugin_window_open(&windows, "silk/5-Audio"));
        assert!(!is_plugin_window_open(&windows, "Silk/2-Audio"));
    }

    #[test]
    fn toggle_looks_only_after_live_is_in_front_and_its_windows_are_back() {
        // Hidden behind another app, the window reappears on the third look, then closes.
        let (front, looks, pressed) = (Cell::new(false), Cell::new(0), Cell::new(false));
        let result = toggle_window(
            &mut || {
                front.set(true);
                Ok(())
            },
            &mut || {
                assert!(front.get());
                looks.set(looks.get() + 1);
                looks.get() >= 3 && !pressed.get()
            },
            &mut || {
                pressed.set(true);
                Ok(())
            },
        );
        assert_eq!(result.ok(), Some((true, false)));

        let pressed = Cell::new(false);
        let opened = toggle_window(&mut || Ok(()), &mut || pressed.get(), &mut || {
            pressed.set(true);
            Ok(())
        });
        assert_eq!(opened.ok(), Some((false, true)));
        let stuck = toggle_window(&mut || Ok(()), &mut || true, &mut || Ok(()));
        assert_eq!(stuck.ok(), Some((true, true)));
    }

    #[test]
    fn toggle_sends_the_shortcut_only_while_live_is_in_front() {
        let script = keys_script(&[TOGGLE_KEY]);
        let lines: Vec<&str> = script.lines().map(str::trim).collect();
        let key = lines
            .iter()
            .position(|line| *line == "key code 35 using {command down, option down}")
            .unwrap();
        assert_eq!(
            lines[key - 1],
            r#"if not (frontmost of process "Live") then return "focus_lost""#
        );
        assert_eq!(script.matches("key code").count(), 1);

        assert!(toggle_outcome("sent").is_ok());
        let Err(Stop::Error(err)) = toggle_outcome("focus_lost") else {
            panic!("expected an error");
        };
        assert_eq!(err.code, "INTERNAL_ERROR");
        assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
        assert!(err.message.contains("Another app came to the front"));
        assert!(err.hint.as_deref().unwrap().contains("leave Live in front"));
    }

    fn run_open(
        open_now: bool,
        appears_after_press: bool,
        outcomes: &[&str],
    ) -> (Result<bool, String>, usize) {
        let mut outcomes: Vec<String> = outcomes.iter().map(|o| (*o).to_string()).collect();
        let mut presses = 0;
        let result = ensure_window_open(&mut || open_now, &mut || appears_after_press, &mut || {
            presses += 1;
            Ok(outcomes.remove(0))
        });
        (result, presses)
    }

    #[test]
    fn open_leaves_a_visible_window_alone() {
        assert_eq!(run_open(true, false, &[]), (Ok(true), 0));
    }

    #[test]
    fn open_presses_the_wrench_of_a_closed_window() {
        assert_eq!(run_open(false, false, &["pressed"]), (Ok(false), 1));
    }

    #[test]
    fn open_shows_a_hidden_window_whose_wrench_is_still_on() {
        assert_eq!(run_open(false, true, &["pressed_on"]), (Ok(false), 1));
    }

    #[test]
    fn open_presses_again_when_the_first_press_only_turned_the_wrench_off() {
        assert_eq!(
            run_open(false, false, &["pressed_on", "pressed"]),
            (Ok(false), 2)
        );
    }

    #[test]
    fn open_reports_a_missing_wrench() {
        assert_eq!(
            run_open(false, false, &[""]),
            (
                Err("no accessibility element with that identifier".to_string()),
                1
            )
        );
    }
}
