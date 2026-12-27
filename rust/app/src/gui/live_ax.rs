//! Live controls the Remote Script cannot reach on Live 12.4 (the Cue Out routing and a
//! clip's groove chooser), used through their accessibility identifiers (macOS only),
//! mirroring `src/ableton_cli/live_ax.py`.

use std::fmt::Display;
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::errors::{AppError, Stop};
use crate::gui::live_dialog::PROCESS_NAME;
use crate::gui::live_menu::{ACTIVATE_SCRIPT, fail, select_clip};
use crate::gui::macos;
use crate::output;
use crate::pystr;
use crate::remote::call;

pub const CUE_OUT: &str = "SessionView.MainTrack.Mixer.CueOut";
pub const GROOVE_CHOOSER: &str = "ClipDetailView.MainProperties.ClipGrooveView.GrooveChooser";
const KEY_HOME: u16 = 115;
const KEY_DOWN: u16 = 125;
const KEY_RETURN: u16 = 36;
const MAX_ITEMS: usize = 64;
const AX_HINT: &str = "Allow the terminal app under System Settings > Privacy & Security > \
                       Accessibility, and check that Live is running.";
const CUE_HINT: &str =
    "Show the Session View mixer's In/Out section (View > In/Out), then try again.";
const GROOVE_HINT: &str =
    "Show the clip in Clip View with its Groove chooser visible, then try again.";

/// Only a Remote Script call Live's API cannot do falls back to Live's window.
pub fn gui_fallback_allowed(error: &AppError, headless: bool) -> bool {
    let reason = error
        .details
        .as_ref()
        .and_then(|details| details.get("reason"))
        .and_then(Value::as_str);
    !headless && macos::is_macos() && reason == Some("not_supported_by_live_api")
}

/// What the steps need from Live's window; the tests answer it without Live.
pub trait LiveWindow {
    /// The value of the element with this AXIdentifier in window 1; `None` if absent.
    fn value(&mut self, identifier: &str) -> Result<Option<String>, Stop>;
    /// AXPress the element with this AXIdentifier; `false` if window 1 has none.
    fn press(&mut self, identifier: &str) -> Result<bool, Stop>;
    fn keys(&mut self, codes: &[u16]) -> Result<(), Stop>;
    /// Close Live's Settings window if a chooser's Configure... item opened it.
    fn close_settings(&mut self) -> Result<bool, Stop>;
    fn activate(&mut self) -> Result<(), Stop>;
    fn pause(&mut self, ms: u64);
}

/// Live's real window, through System Events.
struct Osa;

// Window 1 is Live's main window unless a popup menu is open; the list must be stored in a
// variable first: looping over the expression itself silently matches nothing.
fn find_script(identifier: &str, action: &str) -> String {
    format!(
        r#"
tell application "System Events" to tell process "{PROCESS_NAME}"
  set els to entire contents of window 1
  repeat with r in els
    set e to contents of r
    try
      if (value of attribute "AXIdentifier" of e) is "{identifier}" then
        {action}
      end if
    end try
  end repeat
  return ""
end tell
"#
    )
}

pub(crate) fn run(script: &str) -> Result<String, Stop> {
    // Walking Live's whole accessibility tree takes seconds, so allow longer than a dialog read.
    match macos::osascript(script, Duration::from_secs(60)) {
        Ok(out) => Ok(out.trim().to_string()),
        Err(err) => Err(fail(
            "INTERNAL_ERROR",
            format!("Could not use Live's window: {}", err.message()),
            AX_HINT,
        )
        .into()),
    }
}

/// Key codes go to the frontmost app, so each one is sent only while that is Live.
pub(crate) fn keys_script<T: Display>(keys: &[T]) -> String {
    let lines: String = keys
        .iter()
        .map(|key| {
            format!(
                "  if not (frontmost of process \"{PROCESS_NAME}\") then return \"focus_lost\"\n  \
                 key code {key}\n  delay 0.05\n"
            )
        })
        .collect();
    format!("tell application \"System Events\"\n{lines}  return \"sent\"\nend tell")
}

pub(crate) fn focus_lost(what: &str, hint: &str) -> Stop {
    fail(
        "INTERNAL_ERROR",
        format!("Another app came to the front, so no more keys were sent to {what}"),
        hint,
    )
    .into()
}

fn keys_outcome(output: &str) -> Result<(), Stop> {
    if output == "sent" {
        return Ok(());
    }
    Err(focus_lost(
        "Live's chooser",
        "The chooser may be open or changed. Check it in Live, then retry and leave Live in front.",
    ))
}

impl LiveWindow for Osa {
    fn value(&mut self, identifier: &str) -> Result<Option<String>, Stop> {
        let out = run(&find_script(
            identifier,
            r#"return "=" & ((value of e) as text)"#,
        ))?;
        Ok(out.strip_prefix('=').map(str::to_string))
    }

    fn press(&mut self, identifier: &str) -> Result<bool, Stop> {
        let action = "perform action \"AXPress\" of e\n        return \"pressed\"";
        Ok(run(&find_script(identifier, action))? == "pressed")
    }

    fn keys(&mut self, codes: &[u16]) -> Result<(), Stop> {
        keys_outcome(&run(&keys_script(codes))?)
    }

    fn close_settings(&mut self) -> Result<bool, Stop> {
        let script = format!(
            r#"
tell application "System Events" to tell process "{PROCESS_NAME}"
  if not (exists window "Settings") then return "false"
  click (first button of window "Settings" whose subrole is "AXCloseButton")
  return "true"
end tell
"#
        );
        Ok(run(&script)? == "true")
    }

    fn activate(&mut self) -> Result<(), Stop> {
        run(ACTIVATE_SCRIPT)?;
        Ok(())
    }

    fn pause(&mut self, ms: u64) {
        thread::sleep(Duration::from_millis(ms));
    }
}

fn missing(what: &str, hint: &str) -> Stop {
    fail(
        "INTERNAL_ERROR",
        format!("Live's {what} is not on screen"),
        hint,
    )
    .into()
}

/// Open the chooser and commit the item `steps` below the first one.
fn choose(
    win: &mut dyn LiveWindow,
    identifier: &str,
    steps: usize,
    what: &str,
    hint: &str,
) -> Result<(), Stop> {
    if !win.press(identifier)? {
        return Err(missing(what, hint));
    }
    win.pause(300);
    let mut codes = vec![KEY_HOME];
    codes.extend(std::iter::repeat_n(KEY_DOWN, steps));
    codes.push(KEY_RETURN);
    win.keys(&codes)?;
    win.pause(500);
    Ok(())
}

fn cue_value(
    win: &mut dyn LiveWindow,
    show_session: &mut dyn FnMut() -> Result<(), Stop>,
) -> Result<String, Stop> {
    if let Some(value) = win.value(CUE_OUT)? {
        return Ok(value);
    }
    // Cue Out shows only in Session View.
    show_session()?;
    win.pause(400);
    win.value(CUE_OUT)?
        .ok_or_else(|| missing("Cue Out chooser", CUE_HINT))
}

fn cue_result(routing: &str) -> Map<String, Value> {
    // Live lists the choices only in the open popup menu, which has no accessibility
    // children; walking it would change the routing, so the list is left out.
    output::object(json!({ "routing": routing, "available_routings": Value::Null }))
}

fn get_cue_routing(
    win: &mut dyn LiveWindow,
    show_session: &mut dyn FnMut() -> Result<(), Stop>,
) -> Result<Map<String, Value>, Stop> {
    Ok(cue_result(&cue_value(win, show_session)?))
}

/// Step through Cue Out's items until it shows `routing`; restore it if none does.
fn set_cue_routing(
    win: &mut dyn LiveWindow,
    show_session: &mut dyn FnMut() -> Result<(), Stop>,
    routing: &str,
) -> Result<Map<String, Value>, Stop> {
    let original = cue_value(win, show_session)?;
    if original == routing {
        return Ok(cue_result(routing));
    }
    win.activate()?; // the keys go to the frontmost app
    win.pause(400);
    let mut seen: Vec<String> = Vec::new();
    for steps in 0..MAX_ITEMS {
        choose(win, CUE_OUT, steps, "Cue Out chooser", CUE_HINT)?;
        if win.close_settings()? {
            break; // past the last routing: Live opened Configure... (the Settings window)
        }
        let value = cue_value(win, show_session)?;
        if value == routing {
            return Ok(cue_result(&value));
        }
        if seen.last() == Some(&value) {
            break; // Down no longer moves: the list ended
        }
        seen.push(value);
    }
    if let Some(index) = seen.iter().position(|value| *value == original) {
        choose(win, CUE_OUT, index, "Cue Out chooser", CUE_HINT)?;
    }
    Err(fail(
        "INVALID_ARGUMENT",
        format!("Unsupported cue routing: {routing}"),
        &format!("Use one of the exact routing names: {}", seen.join(", ")),
    )
    .into())
}

/// Pick the groove chooser's first item, None, and check that Live shows it.
fn pick_no_groove(win: &mut dyn LiveWindow) -> Result<(), Stop> {
    win.activate()?;
    win.pause(400);
    choose(win, GROOVE_CHOOSER, 0, "groove chooser", GROOVE_HINT)?;
    match win.value(GROOVE_CHOOSER)? {
        None => Err(missing("groove chooser", GROOVE_HINT)),
        Some(value) if value != "None" => Err(fail(
            "INTERNAL_ERROR",
            format!(
                "Live's groove chooser shows {} instead of None",
                pystr::repr_str(&value)
            ),
            "Pick Groove: None in Live's clip view.",
        )
        .into()),
        Some(_) => Ok(()),
    }
}

fn show_session(client: &mut AbletonClient) -> Result<(), Stop> {
    call(client, "view_show", json!({ "view": "session" }))?;
    Ok(())
}

pub fn cue_routing_get(client: &mut AbletonClient) -> Result<Map<String, Value>, Stop> {
    get_cue_routing(&mut Osa, &mut || show_session(client))
}

pub fn cue_routing_set(
    client: &mut AbletonClient,
    routing: &str,
) -> Result<Map<String, Value>, Stop> {
    set_cue_routing(&mut Osa, &mut || show_session(client), routing)
}

/// Clear the clip's groove in Live's clip view, then read it back through the Remote Script.
pub fn clear_groove(
    client: &mut AbletonClient,
    track: i64,
    clip: i64,
) -> Result<Map<String, Value>, Stop> {
    select_clip(client, track, clip)?;
    pick_no_groove(&mut Osa)?;
    call(
        client,
        "clip_groove_get",
        json!({ "track": track, "clip": clip }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::ExitCode;
    use std::collections::BTreeMap;

    /// A Live popup chooser: press opens it, Home/Down move, Return commits; moving past the
    /// last item lands on Configure..., which opens the Settings window.
    struct Chooser {
        items: Vec<&'static str>,
        current: usize,
        cursor: Option<usize>,
    }

    #[derive(Default)]
    struct FakeWindow {
        choosers: BTreeMap<&'static str, Chooser>,
        hidden: bool,
        settings_open: bool,
        focus_lost: bool,
        log: Vec<String>,
    }

    impl FakeWindow {
        fn with(identifier: &'static str, items: Vec<&'static str>, current: usize) -> Self {
            let mut win = Self::default();
            win.choosers.insert(
                identifier,
                Chooser {
                    items,
                    current,
                    cursor: None,
                },
            );
            win
        }

        fn current(&self, identifier: &str) -> &'static str {
            let chooser = &self.choosers[identifier];
            chooser.items[chooser.current]
        }
    }

    impl LiveWindow for FakeWindow {
        fn value(&mut self, identifier: &str) -> Result<Option<String>, Stop> {
            if self.hidden {
                return Ok(None);
            }
            Ok(self
                .choosers
                .get(identifier)
                .map(|c| c.items[c.current].to_string()))
        }

        fn press(&mut self, identifier: &str) -> Result<bool, Stop> {
            self.log.push(format!("press {identifier}"));
            match self.choosers.get_mut(identifier) {
                Some(chooser) if !self.hidden => {
                    chooser.cursor = Some(chooser.current);
                    Ok(true)
                }
                _ => Ok(false),
            }
        }

        fn keys(&mut self, codes: &[u16]) -> Result<(), Stop> {
            self.log.push(format!("keys {codes:?}"));
            if self.focus_lost {
                return keys_outcome("focus_lost");
            }
            for chooser in self.choosers.values_mut() {
                let Some(mut cursor) = chooser.cursor else {
                    continue;
                };
                for code in codes {
                    match *code {
                        KEY_HOME => cursor = 0,
                        KEY_DOWN => cursor += 1,
                        KEY_RETURN => {
                            if cursor < chooser.items.len() {
                                chooser.current = cursor;
                            } else {
                                self.settings_open = true;
                            }
                        }
                        _ => panic!("unexpected key {code}"),
                    }
                }
                chooser.cursor = None;
            }
            Ok(())
        }

        fn close_settings(&mut self) -> Result<bool, Stop> {
            Ok(std::mem::take(&mut self.settings_open))
        }

        fn activate(&mut self) -> Result<(), Stop> {
            self.log.push("activate".to_string());
            Ok(())
        }

        fn pause(&mut self, _ms: u64) {}
    }

    fn cue_window(current: usize) -> FakeWindow {
        FakeWindow::with(CUE_OUT, vec!["1/2", "1", "2"], current)
    }

    #[test]
    fn get_reads_cue_out_and_shows_session_view_only_when_needed() {
        let mut win = cue_window(1);
        let mut shown = 0;
        let got = get_cue_routing(&mut win, &mut || {
            shown += 1;
            Ok(())
        })
        .ok()
        .unwrap();
        assert_eq!(
            Value::Object(got),
            json!({"routing": "1", "available_routings": null})
        );
        assert_eq!(shown, 0);
        assert!(win.log.is_empty());

        let mut hidden = cue_window(0);
        hidden.hidden = true;
        let Err(Stop::Error(err)) = get_cue_routing(&mut hidden, &mut || Ok(())) else {
            panic!("expected an error");
        };
        assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
        assert!(err.hint.as_deref().unwrap().contains("View > In/Out"));
    }

    #[test]
    fn set_steps_down_until_live_shows_the_target() {
        let mut win = cue_window(0);
        let got = set_cue_routing(&mut win, &mut || Ok(()), "2").ok().unwrap();
        assert_eq!(
            Value::Object(got),
            json!({"routing": "2", "available_routings": null})
        );
        assert_eq!(win.current(CUE_OUT), "2");
        assert_eq!(
            win.log,
            [
                "activate",
                "press SessionView.MainTrack.Mixer.CueOut",
                "keys [115, 36]",
                "press SessionView.MainTrack.Mixer.CueOut",
                "keys [115, 125, 36]",
                "press SessionView.MainTrack.Mixer.CueOut",
                "keys [115, 125, 125, 36]",
            ]
        );
    }

    #[test]
    fn set_stops_when_another_app_takes_the_focus() {
        let mut win = cue_window(0);
        win.focus_lost = true;
        let Err(Stop::Error(err)) = set_cue_routing(&mut win, &mut || Ok(()), "2") else {
            panic!("expected an error");
        };
        assert_eq!(err.code, "INTERNAL_ERROR");
        assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
        assert!(err.message.contains("came to the front"));
        assert_eq!(win.log.iter().filter(|l| l.starts_with("keys")).count(), 1);
        assert_eq!(win.current(CUE_OUT), "1/2");
    }

    #[test]
    fn every_key_is_guarded_by_a_frontmost_check() {
        let script = keys_script(&[KEY_HOME, KEY_RETURN]);
        let lines: Vec<&str> = script.lines().map(str::trim).collect();
        let keys: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].starts_with("key code"))
            .collect();
        assert_eq!(keys.len(), 2);
        for i in keys {
            assert_eq!(
                lines[i - 1],
                r#"if not (frontmost of process "Live") then return "focus_lost""#
            );
        }
        assert!(keys_outcome("sent").is_ok());
    }

    #[test]
    fn activation_names_no_live_edition() {
        assert!(ACTIVATE_SCRIPT.contains(&format!("process \"{PROCESS_NAME}\"")));
        assert!(!ACTIVATE_SCRIPT.contains("Ableton"));
    }

    #[test]
    fn set_to_the_current_value_changes_nothing() {
        let mut win = cue_window(1);
        assert!(set_cue_routing(&mut win, &mut || Ok(()), "1").is_ok());
        assert!(win.log.is_empty());
    }

    #[test]
    fn set_unknown_name_closes_settings_restores_and_lists_values() {
        let mut win = cue_window(1);
        let Err(Stop::Error(err)) = set_cue_routing(&mut win, &mut || Ok(()), "Ext. Out") else {
            panic!("expected INVALID_ARGUMENT");
        };
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert_eq!(err.exit_code, ExitCode::InvalidArgument);
        assert_eq!(err.message, "Unsupported cue routing: Ext. Out");
        assert_eq!(
            err.hint.as_deref(),
            Some("Use one of the exact routing names: 1/2, 1, 2")
        );
        assert_eq!(win.current(CUE_OUT), "1");
        assert!(!win.settings_open);
    }

    #[test]
    fn groove_chooser_is_set_to_none() {
        let mut win = FakeWindow::with(GROOVE_CHOOSER, vec!["None", "Swing 16-55"], 1);
        assert!(pick_no_groove(&mut win).is_ok());
        assert_eq!(win.current(GROOVE_CHOOSER), "None");

        let mut absent = FakeWindow::default();
        let Err(Stop::Error(err)) = pick_no_groove(&mut absent) else {
            panic!("expected an error");
        };
        assert!(err.message.contains("groove chooser"));
    }

    #[test]
    fn fallback_only_for_not_supported_outside_headless() {
        let mut details = Map::new();
        details.insert("reason".to_string(), json!("not_supported_by_live_api"));
        let unsupported = AppError::with_code(
            "INVALID_ARGUMENT",
            "x",
            None,
            ExitCode::InvalidArgument,
            Some(details),
        );
        let other = AppError::invalid_argument("x", "y");
        assert_eq!(gui_fallback_allowed(&unsupported, false), macos::is_macos());
        assert!(!gui_fallback_allowed(&unsupported, true));
        assert!(!gui_fallback_allowed(&other, false));
    }
}
