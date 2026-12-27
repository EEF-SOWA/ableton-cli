//! Menu-driven track operations (group, ungroup, freeze, unfreeze, flatten, bounce, to-midi,
//! list, run) on macOS, mirroring `src/ableton_cli/live_menu.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::errors::{AppError, ExitCode, Stop};
use crate::gui::live_dialog::{
    FRONT_WINDOW, LiveDialog, PROCESS_NAME, click_button, find_ref, read_error, read_live_dialog,
    snapshot_tree,
};
use crate::gui::macos::{self, OsaError, WindowInfo};
use crate::gui::{py_repr_str_list, unsupported_os_error};
use crate::output;
use crate::pystr;
use crate::remote::{call, internal_error, py_truthy};

pub type Point = (f64, f64);

const DESTRUCTIVE_WORDS: [&str; 10] = [
    "bounce",
    "flatten",
    "delete",
    "save",
    "new live set",
    "quit",
    "cut",
    "crop",
    "consolidate",
    "revert",
];
// Saves the Set to its own file, which 'live-set save' does without confirmation too.
const SAFE_ITEMS: [&str; 1] = ["save live set"];
// In the order Live 12.4 appends them to a header's title; it never shows Armed with Frozen.
const HEADER_STATES: [&str; 4] = [", Armed", ", Frozen", ", Soloed", ", Deactivated"];

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn has_word_start(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(needle) {
        let idx = offset + pos;
        let boundary = match haystack[..idx].chars().next_back() {
            None => true,
            Some(c) => !is_word_char(c),
        };
        if boundary {
            return true;
        }
        offset = idx + needle.len();
    }
    false
}

pub fn is_destructive_menu_item(item: &str) -> bool {
    let lower = item.to_lowercase();
    if SAFE_ITEMS.contains(&lower.as_str()) {
        return false;
    }
    DESTRUCTIVE_WORDS
        .iter()
        .any(|word| has_word_start(&lower, word))
}

fn check_destructive_confirmation(menu: &str, item: &str, yes: bool) -> Result<(), Stop> {
    if !yes && is_destructive_menu_item(item) {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("{menu} > {item} discards or replaces data and requires --yes"),
            "Add --yes to confirm.",
        )
        .into());
    }
    Ok(())
}

fn to_midi_item(kind: &str) -> Option<&'static str> {
    match kind {
        "slice" => Some("Slice to New MIDI Track"),
        "melody" => Some("Convert Melody to New MIDI Track"),
        "harmony" => Some("Convert Harmony to New MIDI Track"),
        "drums" => Some("Convert Drums to New MIDI Track"),
        _ => None,
    }
}

pub(crate) fn fail(code: &str, message: impl Into<String>, hint: &str) -> AppError {
    let exit_code = if code == "INVALID_ARGUMENT" {
        ExitCode::InvalidArgument
    } else {
        ExitCode::ExecutionFailed
    };
    AppError::with_code(code, message, Some(hint.to_string()), exit_code, None)
}

fn require_macos() -> Result<(), Stop> {
    if !macos::is_macos() {
        return Err(
            unsupported_os_error("live-menu needs macOS", "Use Live's menus directly.").into(),
        );
    }
    Ok(())
}

fn menu_item_expr(menu: &str, item: &str) -> String {
    format!(
        "menu item \"{item}\" of menu 1 of menu bar item \"{menu}\" of menu bar 1 \
         of process \"{PROCESS_NAME}\""
    )
}

fn menu_enabled(menu: &str, item: &str) -> Result<bool, OsaError> {
    let script = format!(
        "tell application \"System Events\" to get enabled of {}",
        menu_item_expr(menu, item)
    );
    match macos::osascript(&script, Duration::from_secs(15)) {
        Ok(out) => Ok(out.trim() == "true"),
        Err(err @ OsaError::Failed(_)) => {
            if err.is_assistive_denied() {
                Err(err)
            } else {
                Ok(false)
            }
        }
        Err(err) => Err(err),
    }
}

fn click_menu_accessibility(menu: &str, item: &str) -> Result<(), Stop> {
    let menubar_tree = snapshot_tree("menubar").map_err(|_| Stop::Fallback)?;
    let Some(menu_ref) = find_ref(&menubar_tree, menu, None) else {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Live has no menu named {}", pystr::repr_str(menu)),
            "Run live-menu list without a menu to see them.",
        )
        .into());
    };
    macos::agent_desktop(&["click", &menu_ref]).map_err(|_| Stop::Fallback)?;
    let menu_tree = snapshot_tree("menu").map_err(|_| Stop::Fallback)?;
    let Some(item_ref) = find_ref(&menu_tree, item, None) else {
        return Err(fail(
            "INTERNAL_ERROR",
            format!("Live's {menu} > {item} is not in the open menu"),
            "Check the name with live-menu list.",
        )
        .into());
    };
    if let Err(err) = macos::agent_desktop(&["click", &item_ref]) {
        return Err(fail(
            "INTERNAL_ERROR",
            format!("Live's {menu} > {item} could not be clicked"),
            &format!("{err}. Check the item is enabled in Live."),
        )
        .into());
    }
    Ok(())
}

pub(crate) fn click_menu(menu: &str, item: &str) -> Result<(), Stop> {
    match menu_enabled(menu, item) {
        Ok(true) => {}
        Ok(false) => {
            return Err(fail(
                "INTERNAL_ERROR",
                format!("Live's {menu} > {item} is not available for this selection"),
                "Check the target in Live; the menu item is greyed out.",
            )
            .into());
        }
        Err(err) if err.is_assistive_denied() => return click_menu_accessibility(menu, item),
        Err(_) => return Err(Stop::Fallback),
    }

    let script = format!(
        "tell application \"System Events\" to click {}",
        menu_item_expr(menu, item)
    );
    match macos::osascript(&script, Duration::from_secs(15)) {
        Ok(_) => Ok(()),
        Err(err) if err.is_assistive_denied() => click_menu_accessibility(menu, item),
        Err(_) => Err(Stop::Fallback),
    }
}

/// Brings Live forward by process name, which every Live edition shares.
pub const ACTIVATE_SCRIPT: &str =
    r#"tell application "System Events" to set frontmost of process "Live" to true"#;

fn activate() -> Result<(), Stop> {
    match macos::osascript(ACTIVATE_SCRIPT, Duration::from_secs(15)) {
        Ok(_) => Ok(()),
        // The callers' next step handles a missing Accessibility grant.
        Err(err) if err.is_assistive_denied() => Ok(()),
        Err(err) => Err(fail(
            "INTERNAL_ERROR",
            format!("Could not bring Live to the front: {}", err.message()),
            "Check that Live is running, then try again.",
        )
        .into()),
    }
}

/// What Live's Session View headers say about where to click.
#[derive(Default)]
struct Headers {
    /// Live's main window: x, y, width, height.
    window: (f64, f64, f64, f64),
    points: BTreeMap<String, Point>,
    /// Tracks whose name fits a header that another track or header fits too.
    ambiguous: BTreeSet<String>,
}

/// Whether `title` is `name` plus the states Live appends.
fn is_header_of(title: &str, name: &str) -> bool {
    title.strip_prefix(name).is_some_and(|states| {
        HEADER_STATES
            .iter()
            .fold(states, |rest, state| {
                rest.strip_prefix(state).unwrap_or(rest)
            })
            .is_empty()
    })
}

/// `names` are all tracks of the Set: a title that fits two of them ("Vox" armed, or a track
/// named "Vox, Armed") is skipped rather than guessed.
fn parse_headers(output: &str, names: &[String]) -> Headers {
    let mut headers = Headers::default();
    let mut seen = BTreeSet::new();

    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("W|") {
            let nums: Vec<f64> = rest
                .split('|')
                .take(4)
                .filter_map(|v| v.parse::<f64>().ok())
                .collect();
            if nums.len() == 4 {
                headers.window = (nums[0], nums[1], nums[2], nums[3]);
            }
        } else if let Some(rest) = line.strip_prefix("R|") {
            // Split from the right so a '|' inside a track name is preserved.
            let rev_parts: Vec<&str> = rest.rsplitn(5, '|').collect();
            if rev_parts.len() == 5 {
                let owners: Vec<&String> = names
                    .iter()
                    .filter(|name| is_header_of(rev_parts[4], name))
                    .collect();
                let name = match owners[..] {
                    [name] if seen.insert(name) => name,
                    _ => {
                        if let [name] = owners[..] {
                            headers.points.remove(name);
                        }
                        headers.ambiguous.extend(owners.into_iter().cloned());
                        continue;
                    }
                };
                if let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
                    rev_parts[3].parse::<f64>(),
                    rev_parts[2].parse::<f64>(),
                    rev_parts[1].parse::<f64>(),
                    rev_parts[0].parse::<f64>(),
                ) {
                    let px = x + w / 2.0;
                    let py = y + 8.0_f64.min(h / 2.0);
                    let (wx, wy, ww, wh) = headers.window;
                    if wx <= px && px <= wx + ww && wy <= py && py <= wy + wh {
                        headers.points.insert(name.clone(), (px, py));
                    }
                }
            }
        }
    }
    headers
}

impl Headers {
    /// The points to click for `tracks`, or `not_visible` if a header is off screen.
    fn targets<'a>(
        &self,
        tracks: &[&'a String],
        not_visible: impl FnOnce(&[&str]) -> AppError,
    ) -> Result<Vec<(&'a String, Point)>, Stop> {
        let mut missing = Vec::new();
        let mut targets = Vec::new();
        for &track in tracks {
            match self.points.get(track) {
                Some(&point) => targets.push((track, point)),
                None if self.ambiguous.contains(track) => {
                    return Err(fail(
                        "INVALID_ARGUMENT",
                        format!(
                            "The header of track {} cannot be told apart from another one in Live",
                            pystr::repr_str(track)
                        ),
                        "Rename the track, or the one whose name is the same plus a state such as \
                         ', Armed', then try again.",
                    )
                    .into());
                }
                None => missing.push(track.as_str()),
            }
        }
        if !missing.is_empty() {
            return Err(not_visible(&missing).into());
        }
        Ok(targets)
    }
}

/// Refuses a click that would not land in Live's main window. `windows` is front to back; the
/// main window is known by its bounds, since titles need the Screen Recording permission.
fn check_uncovered(
    windows: &[WindowInfo],
    main: (f64, f64, f64, f64),
    track: &str,
    (px, py): Point,
) -> Result<(), Stop> {
    let bounds = |w: &WindowInfo| (w.x as f64, w.y as f64, w.width as f64, w.height as f64);
    let top = windows.iter().filter(|w| w.takes_clicks).find(|w| {
        let (x, y, width, height) = bounds(w);
        x <= px && px < x + width && y <= py && py < y + height
    });
    if top.is_some_and(|w| w.owner == PROCESS_NAME && bounds(w) == main) {
        return Ok(());
    }
    let track = pystr::repr_str(track);
    // Another app's window title can be private (a document or page name).
    let title = top
        .filter(|w| w.owner == PROCESS_NAME)
        .map(|w| w.title.as_str());
    let (message, hint) = match top {
        Some(w) => (
            format!(
                "The header of track {track} is covered by a window of {}{}",
                w.owner,
                title.map_or(String::new(), |t| format!(": {}", pystr::repr_str(t)))
            ),
            "Move or close that window, then try again. Nothing was clicked in it.",
        ),
        None => (
            format!("Live's window is not on screen where the header of track {track} should be"),
            "Show Live's main window, then try again.",
        ),
    };
    let covered_by = top.map(|w| json!({ "owner": w.owner, "title": title }));
    Err(AppError::with_code(
        "INTERNAL_ERROR",
        message,
        Some(hint.to_string()),
        ExitCode::ExecutionFailed,
        Some(output::object(json!({ "covered_by": covered_by }))),
    )
    .into())
}

/// Click the first header and shift-click the rest. Selecting a track can bring up its plug-in
/// windows, so the remaining points are checked again before every click.
fn click_headers(targets: &[(&String, Point)], main: (f64, f64, f64, f64)) -> Result<(), Stop> {
    for (index, &(_, point)) in targets.iter().enumerate() {
        let windows = macos::list_onscreen_windows();
        for &(track, later) in &targets[index..] {
            check_uncovered(&windows, main, track, later)?;
        }
        macos::post_click(point, index > 0);
    }
    Ok(())
}

fn read_headers(names: &[String]) -> Result<Headers, OsaError> {
    let script = format!(
        r#"
tell application "System Events" to tell process "{PROCESS_NAME}"
  set w to {FRONT_WINDOW}
  set {{wx, wy}} to position of w
  set {{ww, wh}} to size of w
  set out to "W|" & wx & "|" & wy & "|" & ww & "|" & wh & linefeed
  repeat with r in rows of outline 1 of group "Session" of group 1 of w
    set {{x, y}} to position of r
    set {{rw, rh}} to size of r
    set out to out & "R|" & (title of r as text) & "|" & x & "|" & y
    set out to out & "|" & rw & "|" & rh & linefeed
  end repeat
  return out
end tell
"#
    );
    let text = macos::osascript(&script, Duration::from_secs(15))?;
    Ok(parse_headers(&text, names))
}

/// Why Live's track headers could not be read: a dialog replaces the window they are in.
fn header_read_error(err: &OsaError, dialog: Option<&LiveDialog>) -> Stop {
    let Some(dialog) = dialog else {
        return read_error(err);
    };
    AppError::with_code(
        "INTERNAL_ERROR",
        format!(
            "Live is waiting on a dialog: {} {}",
            pystr::repr_str(&dialog.message),
            py_repr_str_list(&dialog.buttons)
        ),
        Some("Answer the dialog in Live, then try again.".to_string()),
        ExitCode::ExecutionFailed,
        Some(output::object(json!({ "dialog": dialog.to_value() }))),
    )
    .into()
}

fn raise_if_refused() -> Result<(), Stop> {
    if let Some(dialog) = read_live_dialog()
        && dialog.buttons.len() == 1
        && dialog.buttons[0] != "Cancel"
        && !dialog.message.is_empty()
    {
        click_button(&dialog.buttons[0])?;
        return Err(fail(
            "INTERNAL_ERROR",
            format!("Live refused: {}", dialog.message),
            "Fix what Live says, then try again.",
        )
        .into());
    }
    Ok(())
}

fn index_ref(index: i64) -> Value {
    json!({ "mode": "index", "index": index })
}

fn track_names(client: &mut AbletonClient) -> Result<Vec<String>, Stop> {
    let res = call(client, "tracks_list", json!({}))?;
    let tracks = res
        .get("tracks")
        .and_then(Value::as_array)
        .ok_or_else(internal_error)?;
    tracks
        .iter()
        .map(|t| {
            t.get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(internal_error)
        })
        .collect()
}

fn track_flag(client: &mut AbletonClient, track: i64, key: &str) -> Result<bool, Stop> {
    let res = call(
        client,
        "lom_get",
        json!({ "kind": "track", "track": track }),
    )?;
    let values = res
        .get("values")
        .and_then(Value::as_object)
        .ok_or_else(internal_error)?;
    Ok(values.get(key).is_some_and(py_truthy))
}

/// Select the clip and give the clip view keyboard focus: with focus elsewhere (a track
/// header click, another view) Live greys out the Convert items for a selected clip.
pub(crate) fn select_clip(client: &mut AbletonClient, track: i64, clip: i64) -> Result<(), Stop> {
    call(
        client,
        "view_select",
        json!({
            "track_ref": index_ref(track),
            "scene": Value::Null,
            "clip": clip,
            "device_ref": Value::Null,
        }),
    )?;
    call(
        client,
        "lom_call",
        json!({
            "kind": "application", "track": Value::Null, "clip": Value::Null,
            "scene": Value::Null, "track_ref": Value::Null, "device_ref": Value::Null,
            "chain": Value::Null, "note": Value::Null, "parameter": Value::Null,
            "index": Value::Null, "method": "focus_view", "args": ["Detail/Clip"],
        }),
    )?;
    thread::sleep(Duration::from_millis(300));
    Ok(())
}

fn select_track(
    client: &mut AbletonClient,
    track: i64,
    names: &[String],
    clip: Option<i64>,
    headless: bool,
) -> Result<(), Stop> {
    if track < 0 || (track as usize) >= names.len() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("track {track} is not in the set"),
            "Use an index from tracks list.",
        )
        .into());
    }
    if headless {
        call(client, "view_show", json!({ "view": "session" }))?;
        call(
            client,
            "view_select",
            json!({
                "track_ref": index_ref(track),
                "scene": Value::Null,
                "clip": Value::Null,
                "device_ref": Value::Null,
            }),
        )?;
        thread::sleep(Duration::from_millis(300));
        if let Some(clip_idx) = clip {
            select_clip(client, track, clip_idx)?;
        }
        return Ok(());
    }
    let track_name = &names[track as usize];
    if names.iter().filter(|n| *n == track_name).count() > 1 {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!(
                "Track names must be unique to pick the right header: {}",
                pystr::repr_str(track_name)
            ),
            "Rename the duplicate tracks first.",
        )
        .into());
    }
    call(client, "view_show", json!({ "view": "session" }))?;
    call(
        client,
        "view_select",
        json!({
            "track_ref": index_ref(track),
            "scene": Value::Null,
            "clip": Value::Null,
            "device_ref": Value::Null,
        }),
    )?;
    activate()?;
    thread::sleep(Duration::from_millis(400));

    let headers = match read_headers(names) {
        Ok(headers) => Some(headers),
        Err(err) if err.is_assistive_denied() => None,
        Err(err) => return Err(header_read_error(&err, read_live_dialog().as_ref())),
    };
    if let Some(headers) = headers {
        let targets = headers.targets(&[track_name], |_| {
            fail(
                "INTERNAL_ERROR",
                "The track header is not visible",
                "Scroll Live to show it.",
            )
        })?;
        click_headers(&targets, headers.window)?;
        thread::sleep(Duration::from_millis(300));
    }
    if let Some(clip_idx) = clip {
        select_clip(client, track, clip_idx)?;
    }
    Ok(())
}

pub fn validate_headless_group(first: i64, last: i64) -> Result<(), Stop> {
    if first != last {
        return Err(fail(
            "INVALID_ARGUMENT",
            "live-menu group with multiple tracks requires foreground header clicks and cannot run in --headless mode",
            "Use offline 'ableton-cli set group create --path <set.als> --out <new.als> ...' or re-run without --headless.",
        )
        .into());
    }
    Ok(())
}

pub fn group_tracks(
    client: &mut AbletonClient,
    first: i64,
    last: i64,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let names = track_names(client)?;
    if first < 0 || first > last || (last as usize) >= names.len() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("tracks {first}..{last} are not in the set"),
            "Use indexes from tracks list.",
        )
        .into());
    }
    let wanted: Vec<String> = names[(first as usize)..=(last as usize)].to_vec();
    if headless {
        validate_headless_group(first, last)?;
        call(client, "view_show", json!({ "view": "session" }))?;
        call(
            client,
            "view_select",
            json!({
                "track_ref": index_ref(first),
                "scene": Value::Null,
                "clip": Value::Null,
                "device_ref": Value::Null,
            }),
        )?;
        thread::sleep(Duration::from_millis(300));
        click_menu("Edit", "Group Tracks")?;
        thread::sleep(Duration::from_millis(800));
    } else {
        let unique: BTreeSet<&String> = wanted.iter().collect();
        let has_dup = unique.len() != wanted.len()
            || wanted
                .iter()
                .any(|w| names.iter().filter(|n| *n == w).count() > 1);
        if has_dup {
            return Err(fail(
                "INVALID_ARGUMENT",
                "The tracks to group need unique names",
                "Rename duplicates first.",
            )
            .into());
        }

        call(client, "view_show", json!({ "view": "session" }))?;
        call(
            client,
            "view_select",
            json!({
                "track_ref": index_ref(first),
                "scene": Value::Null,
                "clip": Value::Null,
                "device_ref": Value::Null,
            }),
        )?;
        activate()?;
        thread::sleep(Duration::from_millis(400));

        let first_name = &wanted[0];
        let last_name = &wanted[wanted.len() - 1];
        let headers = match read_headers(&names) {
            Ok(headers) => headers,
            Err(err) if err.is_assistive_denied() => {
                return Err(fail(
                    "INTERNAL_ERROR",
                    "Grouping needs to click track headers, which needs Accessibility permission",
                    "Give the terminal Accessibility permission, or select the tracks in Live and use live-menu run Edit 'Group Tracks'.",
                )
                .into());
            }
            Err(err) => return Err(header_read_error(&err, read_live_dialog().as_ref())),
        };

        let ends = if first == last {
            vec![first_name]
        } else {
            vec![first_name, last_name]
        };
        let targets = headers.targets(&ends, |missing| {
            fail(
                "INTERNAL_ERROR",
                format!("Track headers not visible in Live: {}", missing.join(", ")),
                "Scroll Live's Session View so both tracks show, or group fewer tracks.",
            )
        })?;
        click_headers(&targets, headers.window)?;
        thread::sleep(Duration::from_millis(300));
        click_menu("Edit", "Group Tracks")?;
        thread::sleep(Duration::from_millis(800));
    }

    let after = track_names(client)?;
    if after.len() != names.len() + 1 || !track_flag(client, first, "is_foldable")? {
        return Err(fail(
            "INTERNAL_ERROR",
            "Live did not group the tracks as asked",
            "Check Live's selection and undo if something else was grouped.",
        )
        .into());
    }
    let mut grouped = Vec::new();
    for i in (first + 1)..=(last + 1) {
        if track_flag(client, i, "is_grouped")? {
            grouped.push(i);
        }
    }
    if grouped.len() != wanted.len() {
        return Err(fail(
            "INTERNAL_ERROR",
            "Live did not group the tracks as asked",
            "Check Live's selection and undo if something else was grouped.",
        )
        .into());
    }
    Ok(output::object(json!({
        "group_track": first,
        "grouped": grouped,
        "track_count": after.len(),
    })))
}

pub fn ungroup_track(
    client: &mut AbletonClient,
    track: i64,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let names = track_names(client)?;
    if track < 0 || (track as usize) >= names.len() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("track {track} is not in the set"),
            "Use an index from tracks list.",
        )
        .into());
    }
    if !track_flag(client, track, "is_foldable")? {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Track {track} is not a group track"),
            "Ungroup a group track.",
        )
        .into());
    }
    select_track(client, track, &names, None, headless)?;
    click_menu("Edit", "Ungroup Tracks")?;
    thread::sleep(Duration::from_millis(800));
    let after = track_names(client)?;
    Ok(output::object(json!({
        "ungrouped": track,
        "track_count": after.len(),
    })))
}

fn select_frozen_track(client: &mut AbletonClient, track: i64, headless: bool) -> Result<(), Stop> {
    let names = track_names(client)?;
    if track < 0 || (track as usize) >= names.len() {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("track {track} is not in the set"),
            "Use an index from tracks list.",
        )
        .into());
    }
    if !track_flag(client, track, "is_frozen")? {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Track {track} is not frozen"),
            "Freeze the track first.",
        )
        .into());
    }
    select_track(client, track, &names, None, headless)
}

fn wait_frozen(
    client: &mut AbletonClient,
    track: i64,
    want_frozen: bool,
    wait_seconds: f64,
) -> Result<bool, Stop> {
    let deadline = Instant::now() + Duration::from_secs_f64(wait_seconds.max(0.0));
    loop {
        thread::sleep(Duration::from_millis(500));
        raise_if_refused()?;
        let is_frozen = track_flag(client, track, "is_frozen")?;
        if is_frozen == want_frozen {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
    }
}

pub fn freeze_track(
    client: &mut AbletonClient,
    track: i64,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let names = track_names(client)?;
    select_track(client, track, &names, None, headless)?;
    click_menu("Edit", "Freeze Track")?;
    if wait_frozen(client, track, true, 120.0)? {
        Ok(output::object(json!({ "track": track, "frozen": true })))
    } else {
        Ok(output::object(json!({
            "track": track,
            "frozen": false,
            "note": "Live is still freezing",
        })))
    }
}

pub fn unfreeze_track(
    client: &mut AbletonClient,
    track: i64,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    select_frozen_track(client, track, headless)?;
    click_menu("Edit", "Unfreeze Track")?;
    if wait_frozen(client, track, false, 30.0)? {
        Ok(output::object(json!({ "track": track, "frozen": false })))
    } else {
        Ok(output::object(json!({
            "track": track,
            "frozen": true,
            "note": "Live is still unfreezing",
        })))
    }
}

pub fn flatten_track(
    client: &mut AbletonClient,
    track: i64,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    select_frozen_track(client, track, headless)?;
    let exists_script = format!(
        "tell application \"System Events\" to exists {}",
        menu_item_expr("Edit", "Flatten")
    );
    let flatten_exists = match macos::osascript(&exists_script, Duration::from_secs(15)) {
        Ok(out) => out,
        Err(err) if err.is_assistive_denied() => "true".to_string(),
        Err(_) => return Err(Stop::Fallback),
    };
    if flatten_exists.trim() == "false" {
        // Live 12.4 replaced Edit > Flatten with Bounce Track in Place, which renders it too.
        return Ok(output::object(json!({
            "track": track,
            "flattened": true,
            "dialog": bounce_in_place()?,
            "via": "Bounce Track in Place",
        })));
    }
    click_menu("Edit", "Flatten")?;
    if wait_frozen(client, track, false, 30.0)? {
        let dialog = read_live_dialog()
            .map(|d| d.to_value())
            .unwrap_or(Value::Null);
        Ok(output::object(json!({
            "track": track,
            "flattened": true,
            "dialog": dialog,
        })))
    } else {
        Ok(output::object(json!({
            "track": track,
            "flattened": false,
            "note": "Live is still flattening",
        })))
    }
}

pub fn bounce_track(
    client: &mut AbletonClient,
    track: i64,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let names = track_names(client)?;
    select_track(client, track, &names, None, headless)?;
    Ok(output::object(json!({
        "track": track,
        "bounced": true,
        "dialog": bounce_in_place()?,
    })))
}

/// Edit > Bounce Track in Place on the selected track; returns Live's dialog, if any.
fn bounce_in_place() -> Result<Value, Stop> {
    click_menu("Edit", "Bounce Track in Place")?;
    thread::sleep(Duration::from_secs(1));
    raise_if_refused()?;
    Ok(read_live_dialog()
        .map(|d| d.to_value())
        .unwrap_or(Value::Null))
}

pub fn clip_to_midi(
    client: &mut AbletonClient,
    kind: &str,
    track: i64,
    clip: i64,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let Some(menu_item) = to_midi_item(kind) else {
        return Err(fail(
            "INVALID_ARGUMENT",
            "kind must be one of slice, melody, harmony, drums",
            "Pick a conversion.",
        )
        .into());
    };
    let names = track_names(client)?;
    let before = names.len();
    select_track(client, track, &names, Some(clip), headless)?;
    click_menu("Create", menu_item)?;
    thread::sleep(Duration::from_secs(2));
    raise_if_refused()?;
    let dialog = read_live_dialog()
        .map(|d| d.to_value())
        .unwrap_or(Value::Null);
    let after = track_names(client)?.len();
    let new_track = if after > before {
        json!(track + 1)
    } else {
        Value::Null
    };
    Ok(output::object(json!({
        "kind": kind,
        "new_track": new_track,
        "track_count": after,
        "dialog": dialog,
    })))
}

fn check_quoted<'a>(label: &'a str, what: &str) -> Result<&'a str, Stop> {
    if label.contains('"') || label.contains('\\') {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("{what} must not contain quotes or backslashes"),
            "Use Live's exact name.",
        )
        .into());
    }
    if label.contains(['\n', '\r']) {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("{what} must not contain line breaks"),
            "Use Live's exact name.",
        )
        .into());
    }
    Ok(label)
}

pub fn run_menu_item(
    client: &mut AbletonClient,
    menu: &str,
    item: &str,
    track: Option<i64>,
    yes: bool,
    headless: bool,
) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    check_quoted(menu, "menu")?;
    check_quoted(item, "item")?;
    check_destructive_confirmation(menu, item, yes)?;
    if let Some(track_idx) = track {
        let names = track_names(client)?;
        select_track(client, track_idx, &names, None, headless)?;
    }
    click_menu(menu, item)?;
    thread::sleep(Duration::from_secs(1));
    raise_if_refused()?;
    let dialog = read_live_dialog()
        .map(|d| d.to_value())
        .unwrap_or(Value::Null);
    Ok(output::object(json!({
        "menu": menu,
        "item": item,
        "track": track,
        "dialog": dialog,
    })))
}

pub fn parse_menu_list_output(text: &str) -> Vec<Value> {
    let mut items = Vec::new();
    for line in text.lines() {
        let Some((menu_name, rest)) = line.split_once('|') else {
            continue;
        };
        let Some((name, enabled)) = rest.rsplit_once('|') else {
            continue;
        };
        if !name.is_empty() {
            items.push(json!({
                "menu": menu_name,
                "item": name,
                "enabled": enabled.trim() == "true",
            }));
        }
    }
    items
}

pub fn list_menu_items(menu: Option<&str>) -> Result<Map<String, Value>, Stop> {
    require_macos()?;
    let bars = match menu {
        Some(m) => {
            check_quoted(m, "menu")?;
            format!("{{menu bar item \"{m}\" of menu bar 1}}")
        }
        None => "menu bar items of menu bar 1".to_string(),
    };
    let script = format!(
        r#"
tell application "System Events" to tell process "{PROCESS_NAME}"
  set out to ""
  repeat with mb in ({bars})
    set mn to name of mb
    try
      set ns to name of every menu item of menu 1 of mb
      set es to enabled of every menu item of menu 1 of mb
      repeat with i from 1 to count of ns
        set n to item i of ns
        if n is not missing value then
          set out to out & mn & "|" & n & "|" & (item i of es) & linefeed
        end if
      end repeat
    end try
  end repeat
  return out
end tell
"#
    );
    let text = match macos::osascript(&script, Duration::from_secs(15)) {
        Ok(out) => out,
        Err(OsaError::Failed(msg)) => {
            return Err(fail(
                "INTERNAL_ERROR",
                "Could not read Live's menus",
                &format!("{msg}. Is Live running?"),
            )
            .into());
        }
        Err(_) => return Err(Stop::Fallback),
    };
    let items = parse_menu_list_output(&text);
    if let Some(m) = menu
        && items.is_empty()
    {
        return Err(fail(
            "INVALID_ARGUMENT",
            format!("Live has no menu named {}", pystr::repr_str(m)),
            "Run live-menu list without a menu to see them.",
        )
        .into());
    }
    Ok(output::object(json!({ "items": items })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_labels_reject_characters_that_end_an_applescript_string() {
        assert_eq!(
            check_quoted("Freeze Track", "item").ok(),
            Some("Freeze Track")
        );
        for label in ["a\"b", "a\\b", "a\nb", "a\rb"] {
            assert!(matches!(
                check_quoted(label, "item"),
                Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT"
            ));
        }
    }

    #[test]
    fn a_header_belongs_to_its_track_whatever_states_live_appends() {
        for states in [
            "",
            ", Armed",
            ", Frozen",
            ", Soloed",
            ", Deactivated",
            ", Armed, Deactivated",
            ", Armed, Soloed, Deactivated",
            ", Frozen, Deactivated",
            ", Frozen, Soloed, Deactivated",
        ] {
            for name in ["Vox", "A|B"] {
                assert!(is_header_of(&format!("{name}{states}"), name));
            }
        }
        assert!(!is_header_of("Vox 2, Armed", "Vox"));
        assert!(!is_header_of("Vox, Unknown", "Vox"));
    }

    fn headers(titles: &[&str], names: &[&str]) -> Headers {
        let mut output = "W|0|0|1500|900\n".to_string();
        for (i, title) in titles.iter().enumerate() {
            output += &format!("R|{title}|{}|100|100|60\n", 100 * (i + 1));
        }
        let names: Vec<String> = names.iter().map(|n| (*n).to_string()).collect();
        parse_headers(&output, &names)
    }

    fn target(headers: &Headers, track: &str) -> Result<Point, AppError> {
        let track = track.to_string();
        match headers.targets(&[&track], |_| {
            fail("INTERNAL_ERROR", "not visible", "Scroll")
        }) {
            Ok(targets) => Ok(targets[0].1),
            Err(Stop::Error(err)) => Err(*err),
            Err(Stop::Fallback) => panic!("unexpected fallback"),
        }
    }

    #[test]
    fn a_header_that_fits_two_tracks_is_clicked_for_neither() {
        let names = ["Vox", "Vox, Armed", "Bass"];
        // "Vox" is armed; "Vox, Armed" sits in a folded group, or shows too.
        for titles in [
            &["Vox, Armed", "Bass"][..],
            &["Vox, Armed", "Bass", "Vox, Armed"],
        ] {
            let headers = headers(titles, &names);
            for track in ["Vox", "Vox, Armed"] {
                let err = target(&headers, track).unwrap_err();
                assert_eq!(err.code, "INVALID_ARGUMENT");
                assert!(err.message.contains("cannot be told apart"));
                assert!(err.hint.as_deref().unwrap().contains("Rename the track"));
            }
            assert_eq!(target(&headers, "Bass").ok(), Some((250.0, 108.0)));
        }
        // An unarmed "Vox" has a title no other track can have.
        let clear = headers(&["Vox", "Vox, Armed"], &names);
        assert_eq!(target(&clear, "Vox").ok(), Some((150.0, 108.0)));
        assert!(target(&clear, "Vox, Armed").is_err());
        let hidden = target(&clear, "Bass").unwrap_err();
        assert_eq!(hidden.message, "not visible");
    }

    #[test]
    fn two_headers_with_one_name_are_refused() {
        let headers = headers(&["Main", "Main", "Main"], &["Main"]);
        assert!(headers.points.is_empty());
        assert!(
            target(&headers, "Main")
                .unwrap_err()
                .message
                .contains("told apart")
        );
    }

    #[test]
    fn a_covered_header_is_refused_and_names_the_window() {
        let window = |owner: &str, title: &str, x, width, takes_clicks| WindowInfo {
            owner: owner.to_string(),
            title: title.to_string(),
            number: 1,
            x,
            y: 32,
            width,
            height: 950,
            takes_clicks,
        };
        let main = (0.0, 32.0, 1512.0, 950.0);
        let live = window("Live", "Set", 0, 1512, true);
        let cursor = window("Window Server", "Cursor", 80, 40, false);
        let check = |windows: &[WindowInfo]| check_uncovered(windows, main, "Vox", (100.0, 100.0));

        let beside = window("Live", "Serum/7-Serum", 400, 600, true);
        assert!(check(&[cursor, beside, live.clone()]).is_ok());
        for (owner, title) in [("Live", "Serum/7-Serum"), ("Finder", "Music")] {
            let over = window(owner, title, 50, 600, true);
            let Err(Stop::Error(err)) = check(&[over, live.clone()]) else {
                panic!("expected an error");
            };
            assert_eq!(err.code, "INTERNAL_ERROR");
            assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
            assert!(err.message.contains(owner));
            // Only Live's own window titles are shown.
            let shown = owner == "Live";
            assert_eq!(err.message.contains(title), shown);
            let covered_by = &err.details.as_ref().unwrap()["covered_by"];
            assert_eq!(covered_by["title"] == title, shown);
            assert!(err.hint.as_deref().unwrap().contains("Move or close"));
        }
        assert!(check(&[]).is_err());
    }

    #[test]
    fn a_failed_header_read_names_the_open_dialog_or_the_cause() {
        let failed = OsaError::Failed("Invalid index. (-1719)".to_string());
        let dialog = LiveDialog {
            message: "Create one slice per:".to_string(),
            buttons: vec!["OK".to_string(), "Cancel".to_string()],
        };
        let Stop::Error(err) = header_read_error(&failed, Some(&dialog)) else {
            panic!("expected an error");
        };
        assert_eq!(err.code, "INTERNAL_ERROR");
        assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
        assert_eq!(
            err.message,
            "Live is waiting on a dialog: 'Create one slice per:' ['OK', 'Cancel']"
        );
        assert!(err.hint.as_deref().unwrap().contains("Answer the dialog"));
        assert_eq!(err.details.as_ref().unwrap()["dialog"], dialog.to_value());

        let Stop::Error(err) = header_read_error(&failed, None) else {
            panic!("expected an error");
        };
        assert_eq!(err.exit_code, ExitCode::ExecutionFailed);
        assert!(err.message.contains("Invalid index. (-1719)"));
        let timeout = OsaError::Timeout(Duration::from_secs(15));
        let Stop::Error(err) = header_read_error(&timeout, None) else {
            panic!("expected an error");
        };
        assert_eq!(err.code, "TIMEOUT");
    }

    #[test]
    fn parse_headers_handles_pipes_in_track_names_and_bounds() {
        let output = "\
W|0|0|1500|900
R|Kick|100|100|100|60
R|A|B, Frozen|100|160|100|60
R|Offscreen|100|950|100|60
";
        let names = vec![
            "Kick".to_string(),
            "A|B".to_string(),
            "Offscreen".to_string(),
        ];
        let pts = parse_headers(output, &names).points;
        assert_eq!(pts.get("Kick"), Some(&(150.0, 108.0)));
        assert_eq!(pts.get("A|B"), Some(&(150.0, 168.0)));
        assert!(!pts.contains_key("Offscreen"));
    }

    #[test]
    fn parse_menu_list_output_preserves_pipes_in_menu_names() {
        let raw = "Edit|Undo|true\nEdit|Group Tracks|false\nEdit|Bad\n";
        let items = parse_menu_list_output(raw);
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[1],
            json!({"menu": "Edit", "item": "Group Tracks", "enabled": false})
        );
    }

    #[test]
    fn destructive_menu_items_require_yes_at_a_word_start() {
        for item in [
            "Save Live Set As...",
            "Save Live Set As Default Set...",
            "New Live Set",
            "Quit Live",
            "Cut",
            "Crop Clip(s)",
            "Consolidate",
            "Revert",
            "Bounce Track in Place",
            "Flatten",
            "Delete",
        ] {
            let Err(Stop::Error(err)) = check_destructive_confirmation("File", item, false) else {
                panic!("expected {item} to require --yes");
            };
            assert_eq!(err.code, "INVALID_ARGUMENT");
            assert!(err.message.contains("--yes"), "{item}");
            assert!(check_destructive_confirmation("File", item, true).is_ok());
        }
        for item in ["Save Live Set", "Keyboard Shortcuts", "Autosave", "Undo"] {
            assert!(
                check_destructive_confirmation("File", item, false).is_ok(),
                "{item}"
            );
        }
    }

    #[test]
    fn validate_headless_group_allows_single_and_rejects_range() {
        assert!(validate_headless_group(0, 0).is_ok());
        let Err(Stop::Error(err)) = validate_headless_group(0, 2) else {
            panic!("expected INVALID_ARGUMENT");
        };
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert!(
            err.hint
                .as_deref()
                .unwrap_or("")
                .contains("set group create")
        );
    }
}
