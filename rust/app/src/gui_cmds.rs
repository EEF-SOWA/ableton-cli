//! CLI parsers and command dispatch for Wave 6 macOS GUI commands:
//! `live-dialog`, `live-menu`, `live-set`, `plugin-window`, `screenshot`.

use std::process::ExitCode;

use serde_json::{Value, json};

use crate::commands::Executed;
use crate::errors::{AppError, Stop};
use crate::gui::live_dialog::{UNSAVED_CHOICES, click_recover, read_live_dialog};
use crate::gui::live_menu;
use crate::gui::live_restart::DEFAULT_APP;
use crate::gui::live_set::{
    RESTART_WAIT_SECONDS, hide_live, open_set, restart_set, save_set, start_set,
};
use crate::gui::plugin_window::{open_plugin_window, toggle_plugin_window};
use crate::gui::screenshot::capture_screenshot;
use crate::output;
use crate::pystr;
use crate::remote::{executed, parse_int_arg, require_non_negative};
use crate::runtime::{Runtime, execute_command};

const TRACK_INDEX_HINT: &str = "Use a valid track index from 'ableton-cli tracks list'.";
const DEVICE_INDEX_HINT: &str = "Use a valid device index from 'ableton-cli track info'.";

pub enum LiveDialogCmd {
    Status,
    Recover,
}

pub enum LiveMenuCmd {
    Group {
        first: i64,
        last: i64,
    },
    Ungroup {
        track: i64,
    },
    Freeze {
        track: i64,
    },
    Unfreeze {
        track: i64,
    },
    Flatten {
        track: i64,
        yes: bool,
    },
    Bounce {
        track: i64,
        yes: bool,
    },
    ToMidi {
        kind: String,
        track: i64,
        clip: i64,
    },
    List {
        menu: Option<String>,
    },
    Run {
        menu: String,
        item: String,
        track: Option<i64>,
        yes: bool,
    },
}

pub enum LiveSetCmd {
    Save,
    Hide,
    Start {
        headless: bool,
        path: Option<String>,
        unsaved: String,
        recover: bool,
        app: String,
        yes: bool,
    },
    Open {
        path: String,
        unsaved: String,
        recover: bool,
        app: String,
        yes: bool,
    },
    Restart {
        save: bool,
        path: Option<String>,
        unsaved: String,
        recover: bool,
        app: String,
        yes: bool,
    },
}

pub enum PluginWindowCmd {
    Toggle {
        device: String,
        app: String,
    },
    Open {
        track_index: i64,
        device_index: i64,
        app: String,
    },
}

pub struct ScreenshotCmd {
    pub path: Option<String>,
    pub region: Option<String>,
    pub window: Option<String>,
}

fn split_option(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

/// Splits `args` into `(positionals, saw_double_dash)` while evaluating known `--flags` and
/// `--options`. Returns `None` on unknown/duplicate/missing-value options, `--help`, or invalid
/// option shapes so the original Typer/Click parser handles them identically.
struct ParsedArgs {
    positionals: Vec<(String, bool)>,
    flags: Vec<String>,
    values: Vec<(String, String)>,
}

fn scan_args(args: &[String], bool_flags: &[&str], value_opts: &[&str]) -> Option<ParsedArgs> {
    let mut positionals = Vec::new();
    let mut flags = Vec::new();
    let mut values: Vec<(String, String)> = Vec::new();
    let mut after_double_dash = false;
    let mut iter = args.iter();

    while let Some(token) = iter.next() {
        if !after_double_dash && token == "--" {
            after_double_dash = true;
            continue;
        }
        if !after_double_dash && token.starts_with('-') && token.len() > 1 {
            let (name, inline) = split_option(token);
            if bool_flags.contains(&name) && inline.is_none() {
                if flags.iter().any(|f| f == name) {
                    return None;
                }
                flags.push(name.to_string());
                continue;
            }
            if value_opts.contains(&name) {
                if values.iter().any(|(k, _)| k == name) {
                    return None;
                }
                let val = match inline {
                    Some(v) => v.to_string(),
                    None => iter.next()?.clone(),
                };
                values.push((name.to_string(), val));
                continue;
            }
            return None;
        }
        positionals.push((token.clone(), after_double_dash));
    }

    Some(ParsedArgs {
        positionals,
        flags,
        values,
    })
}

impl ParsedArgs {
    fn has_flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    fn get_value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn positional_int((text, allow_neg): &(String, bool)) -> Option<i64> {
    parse_int_arg(text, *allow_neg)
}

fn positional_text((text, allow_dash): &(String, bool)) -> Option<String> {
    if !*allow_dash && text.starts_with('-') {
        return None;
    }
    Some(text.clone())
}

pub fn parse_live_dialog(args: &[String]) -> Option<LiveDialogCmd> {
    match args {
        [sub] if sub == "status" => Some(LiveDialogCmd::Status),
        [sub] if sub == "recover" => Some(LiveDialogCmd::Recover),
        _ => None,
    }
}

pub fn execute_live_dialog(cmd: &LiveDialogCmd, runtime: &Runtime) -> Option<ExitCode> {
    match cmd {
        LiveDialogCmd::Status => execute_command(runtime, "live-dialog status", json!({}), || {
            let dialog = read_live_dialog().map(|d| d.to_value());
            executed(output::object(json!({ "dialog": dialog })))
        }),
        LiveDialogCmd::Recover => {
            execute_command(runtime, "live-dialog recover", json!({}), || {
                let recovered = click_recover(true, false)?;
                let dialog = read_live_dialog().map(|d| d.to_value());
                executed(output::object(json!({
                    "recovered": recovered,
                    "dialog": dialog,
                })))
            })
        }
    }
}

pub fn parse_live_menu(args: &[String]) -> Option<LiveMenuCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "group" => {
            let parsed = scan_args(rest, &[], &[])?;
            let [first, last] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveMenuCmd::Group {
                first: positional_int(first)?,
                last: positional_int(last)?,
            })
        }
        "ungroup" => {
            let parsed = scan_args(rest, &[], &[])?;
            let [track] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveMenuCmd::Ungroup {
                track: positional_int(track)?,
            })
        }
        "freeze" => {
            let parsed = scan_args(rest, &[], &[])?;
            let [track] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveMenuCmd::Freeze {
                track: positional_int(track)?,
            })
        }
        "unfreeze" => {
            let parsed = scan_args(rest, &[], &[])?;
            let [track] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveMenuCmd::Unfreeze {
                track: positional_int(track)?,
            })
        }
        "flatten" => {
            let parsed = scan_args(rest, &["--yes"], &[])?;
            let [track] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveMenuCmd::Flatten {
                track: positional_int(track)?,
                yes: parsed.has_flag("--yes"),
            })
        }
        "bounce" => {
            let parsed = scan_args(rest, &["--yes"], &[])?;
            let [track] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveMenuCmd::Bounce {
                track: positional_int(track)?,
                yes: parsed.has_flag("--yes"),
            })
        }
        "to-midi" => {
            let parsed = scan_args(rest, &[], &[])?;
            let [kind, track, clip] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveMenuCmd::ToMidi {
                kind: positional_text(kind)?,
                track: positional_int(track)?,
                clip: positional_int(clip)?,
            })
        }
        "list" => {
            let parsed = scan_args(rest, &[], &[])?;
            let menu = match parsed.positionals.as_slice() {
                [] => None,
                [m] => Some(positional_text(m)?),
                _ => return None,
            };
            Some(LiveMenuCmd::List { menu })
        }
        "run" => {
            let parsed = scan_args(rest, &["--yes"], &["--track"])?;
            let [menu, item] = parsed.positionals.as_slice() else {
                return None;
            };
            let track = match parsed.get_value("--track") {
                Some(raw) => Some(parse_int_arg(raw, true)?),
                None => None,
            };
            Some(LiveMenuCmd::Run {
                menu: positional_text(menu)?,
                item: positional_text(item)?,
                track,
                yes: parsed.has_flag("--yes"),
            })
        }
        _ => None,
    }
}

fn require_writable(runtime: &Runtime, command: &str) -> Result<(), Stop> {
    if runtime.read_only {
        return Err(AppError::read_only_violation(command).into());
    }
    Ok(())
}

pub fn execute_live_menu(cmd: &LiveMenuCmd, runtime: &Runtime) -> Option<ExitCode> {
    let (name, args): (&str, Value) = match cmd {
        LiveMenuCmd::Group { first, last } => {
            ("live-menu group", json!({ "first": first, "last": last }))
        }
        LiveMenuCmd::Ungroup { track } => ("live-menu ungroup", json!({ "track": track })),
        LiveMenuCmd::Freeze { track } => ("live-menu freeze", json!({ "track": track })),
        LiveMenuCmd::Unfreeze { track } => ("live-menu unfreeze", json!({ "track": track })),
        LiveMenuCmd::Flatten { track, yes } => {
            ("live-menu flatten", json!({ "track": track, "yes": yes }))
        }
        LiveMenuCmd::Bounce { track, yes } => {
            ("live-menu bounce", json!({ "track": track, "yes": yes }))
        }
        LiveMenuCmd::ToMidi { kind, track, clip } => (
            "live-menu to-midi",
            json!({ "kind": kind, "track": track, "clip": clip }),
        ),
        LiveMenuCmd::List { menu } => ("live-menu list", json!({ "menu": menu })),
        LiveMenuCmd::Run {
            menu,
            item,
            track,
            yes,
        } => (
            "live-menu run",
            json!({ "menu": menu, "item": item, "track": track, "yes": yes }),
        ),
    };

    execute_command(runtime, name, args, || {
        let result = match cmd {
            LiveMenuCmd::Group { first, last } => {
                require_writable(runtime, "live-menu group")?;
                let mut client = runtime.client()?;
                live_menu::group_tracks(&mut client, *first, *last, runtime.headless)?
            }
            LiveMenuCmd::Ungroup { track } => {
                require_writable(runtime, "live-menu ungroup")?;
                let mut client = runtime.client()?;
                live_menu::ungroup_track(&mut client, *track, runtime.headless)?
            }
            LiveMenuCmd::Freeze { track } => {
                require_writable(runtime, "live-menu freeze")?;
                let mut client = runtime.client()?;
                live_menu::freeze_track(&mut client, *track, runtime.headless)?
            }
            LiveMenuCmd::Unfreeze { track } => {
                require_writable(runtime, "live-menu unfreeze")?;
                let mut client = runtime.client()?;
                live_menu::unfreeze_track(&mut client, *track, runtime.headless)?
            }
            LiveMenuCmd::Flatten { track, yes } => {
                if !(*yes || runtime.confirm_destructive) {
                    return Err(AppError::invalid_argument(
                        "Flatten replaces the frozen track's devices and clips with audio \
                         and requires --yes.",
                        "Add --yes to confirm.",
                    )
                    .into());
                }
                require_writable(runtime, "live-menu flatten")?;
                let mut client = runtime.client()?;
                live_menu::flatten_track(&mut client, *track, runtime.headless)?
            }
            LiveMenuCmd::Bounce { track, yes } => {
                if !(*yes || runtime.confirm_destructive) {
                    return Err(AppError::invalid_argument(
                        "Bounce replaces the track's devices and clips with audio \
                         and requires --yes.",
                        "Add --yes to confirm.",
                    )
                    .into());
                }
                require_writable(runtime, "live-menu bounce")?;
                let mut client = runtime.client()?;
                live_menu::bounce_track(&mut client, *track, runtime.headless)?
            }
            LiveMenuCmd::ToMidi { kind, track, clip } => {
                require_writable(runtime, "live-menu to-midi")?;
                let mut client = runtime.client()?;
                live_menu::clip_to_midi(&mut client, kind, *track, *clip, runtime.headless)?
            }
            LiveMenuCmd::List { menu } => live_menu::list_menu_items(menu.as_deref())?,
            LiveMenuCmd::Run {
                menu,
                item,
                track,
                yes,
            } => {
                require_writable(runtime, "live-menu run")?;
                let confirmed = *yes || runtime.confirm_destructive;
                let mut client = runtime.client()?;
                live_menu::run_menu_item(
                    &mut client,
                    menu,
                    item,
                    *track,
                    confirmed,
                    runtime.headless,
                )?
            }
        };
        Ok(Executed {
            result,
            human: None,
        })
    })
}

pub fn parse_live_set(args: &[String]) -> Option<LiveSetCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "save" => {
            if rest.is_empty() {
                Some(LiveSetCmd::Save)
            } else {
                None
            }
        }
        "hide" => {
            if rest.is_empty() {
                Some(LiveSetCmd::Hide)
            } else {
                None
            }
        }
        "start" => {
            let parsed = scan_args(
                rest,
                &["--headless", "--recover", "--yes"],
                &["--path", "--unsaved", "--live-app"],
            )?;
            if !parsed.positionals.is_empty() {
                return None;
            }
            Some(LiveSetCmd::Start {
                headless: parsed.has_flag("--headless"),
                path: parsed.get_value("--path").map(str::to_string),
                unsaved: parsed.get_value("--unsaved").unwrap_or("fail").to_string(),
                recover: parsed.has_flag("--recover"),
                app: parsed
                    .get_value("--live-app")
                    .unwrap_or(DEFAULT_APP)
                    .to_string(),
                yes: parsed.has_flag("--yes"),
            })
        }
        "open" => {
            let parsed = scan_args(rest, &["--recover", "--yes"], &["--unsaved", "--live-app"])?;
            let [path] = parsed.positionals.as_slice() else {
                return None;
            };
            Some(LiveSetCmd::Open {
                path: positional_text(path)?,
                unsaved: parsed.get_value("--unsaved").unwrap_or("fail").to_string(),
                recover: parsed.has_flag("--recover"),
                app: parsed
                    .get_value("--live-app")
                    .unwrap_or(DEFAULT_APP)
                    .to_string(),
                yes: parsed.has_flag("--yes"),
            })
        }
        "restart" => {
            let parsed = scan_args(
                rest,
                &["--save", "--recover", "--yes"],
                &["--path", "--unsaved", "--live-app"],
            )?;
            if !parsed.positionals.is_empty() {
                return None;
            }
            Some(LiveSetCmd::Restart {
                save: parsed.has_flag("--save"),
                path: parsed.get_value("--path").map(str::to_string),
                unsaved: parsed.get_value("--unsaved").unwrap_or("fail").to_string(),
                recover: parsed.has_flag("--recover"),
                app: parsed
                    .get_value("--live-app")
                    .unwrap_or(DEFAULT_APP)
                    .to_string(),
                yes: parsed.has_flag("--yes"),
            })
        }
        _ => None,
    }
}

fn check_unsaved(unsaved: &str, yes: bool) -> Result<(), Stop> {
    if !UNSAVED_CHOICES.contains(&unsaved) {
        return Err(AppError::invalid_argument(
            format!(
                "--unsaved must be one of {}, got {}",
                UNSAVED_CHOICES.join(", "),
                pystr::repr_str(unsaved)
            ),
            "Use --unsaved save, --unsaved discard or --unsaved fail.",
        )
        .into());
    }
    if unsaved == "discard" && !yes {
        return Err(AppError::invalid_argument(
            "--unsaved discard throws away unsaved changes and requires --yes.",
            "Add --yes to confirm, or save the open Set first.",
        )
        .into());
    }
    Ok(())
}

/// The answer to Live's crash-recovery dialog; `None` leaves it open and reports it.
/// Declining discards unsaved work, so it takes the command's own `--yes`: the global one only
/// confirms running the command, and MCP's `confirm` always sends it.
fn recovery_answer(recover: bool, yes: bool) -> Option<bool> {
    (recover || yes).then_some(recover)
}

pub fn execute_live_set(cmd: &LiveSetCmd, runtime: &Runtime) -> Option<ExitCode> {
    let (name, args): (&str, Value) = match cmd {
        LiveSetCmd::Save => ("live-set save", json!({})),
        LiveSetCmd::Hide => ("live-set hide", json!({})),
        LiveSetCmd::Start {
            headless,
            path,
            unsaved,
            recover,
            app,
            yes,
        } => (
            "live-set start",
            json!({
                "headless": headless,
                "path": path,
                "unsaved": unsaved,
                "recover": recover,
                "app": app,
                "yes": yes,
            }),
        ),
        LiveSetCmd::Open {
            path,
            unsaved,
            recover,
            app,
            yes,
        } => (
            "live-set open",
            json!({
                "path": path,
                "unsaved": unsaved,
                "recover": recover,
                "app": app,
                "yes": yes,
            }),
        ),
        LiveSetCmd::Restart {
            save,
            path,
            unsaved,
            recover,
            app,
            yes,
        } => (
            "live-set restart",
            json!({
                "save": save,
                "path": path,
                "unsaved": unsaved,
                "recover": recover,
                "app": app,
                "yes": yes,
            }),
        ),
    };

    execute_command(runtime, name, args, || {
        let result = match cmd {
            LiveSetCmd::Save => {
                require_writable(runtime, "live-set save")?;
                save_set()?
            }
            LiveSetCmd::Hide => {
                require_writable(runtime, "live-set hide")?;
                hide_live()?
            }
            LiveSetCmd::Start {
                headless,
                path,
                unsaved,
                recover,
                app,
                yes,
            } => {
                let confirmed = *yes || runtime.confirm_destructive;
                check_unsaved(unsaved, confirmed)?;
                require_writable(runtime, "live-set start")?;
                let ping_fn = || -> bool {
                    let Ok(mut client) = runtime.client() else {
                        return false;
                    };
                    client.ping().is_ok()
                };
                start_set(
                    ping_fn,
                    path.as_deref(),
                    unsaved,
                    recovery_answer(*recover, *yes),
                    app,
                    *headless || runtime.headless,
                    RESTART_WAIT_SECONDS,
                )?
            }
            LiveSetCmd::Open {
                path,
                unsaved,
                recover,
                app,
                yes,
            } => {
                let confirmed = *yes || runtime.confirm_destructive;
                check_unsaved(unsaved, confirmed)?;
                if unsaved != "fail" {
                    require_writable(runtime, "live-set open")?;
                }
                let mut handled = Vec::new();
                open_set(
                    path,
                    unsaved,
                    recovery_answer(*recover, *yes),
                    app,
                    runtime.headless,
                    60.0,
                    &mut handled,
                )?
            }
            LiveSetCmd::Restart {
                save,
                path,
                unsaved,
                recover,
                app,
                yes,
            } => {
                let confirmed = *yes || runtime.confirm_destructive;
                if !confirmed {
                    return Err(AppError::invalid_argument(
                        "live-set restart quits Live and requires --yes.",
                        "Add --yes to confirm the Live restart.",
                    )
                    .into());
                }
                check_unsaved(unsaved, confirmed)?;
                require_writable(runtime, "live-set restart")?;
                let ping_fn = || -> bool {
                    let Ok(mut client) = runtime.client() else {
                        return false;
                    };
                    client.ping().is_ok()
                };
                restart_set(
                    ping_fn,
                    *save,
                    path.as_deref(),
                    unsaved,
                    recovery_answer(*recover, *yes),
                    app,
                    runtime.headless,
                    RESTART_WAIT_SECONDS,
                )?
            }
        };
        Ok(Executed {
            result,
            human: None,
        })
    })
}

pub fn parse_plugin_window(args: &[String]) -> Option<PluginWindowCmd> {
    let (sub, rest) = args.split_first()?;
    match sub.as_str() {
        "toggle" => {
            let parsed = scan_args(rest, &[], &["--device", "--app"])?;
            if !parsed.positionals.is_empty() {
                return None;
            }
            let device = parsed.get_value("--device")?.to_string();
            let app = parsed.get_value("--app").unwrap_or(DEFAULT_APP).to_string();
            Some(PluginWindowCmd::Toggle { device, app })
        }
        "open" => {
            let parsed = scan_args(rest, &[], &["--track-index", "--device-index", "--app"])?;
            if !parsed.positionals.is_empty() {
                return None;
            }
            let track_index = parse_int_arg(parsed.get_value("--track-index")?, true)?;
            let device_index = parse_int_arg(parsed.get_value("--device-index")?, true)?;
            let app = parsed.get_value("--app").unwrap_or(DEFAULT_APP).to_string();
            Some(PluginWindowCmd::Open {
                track_index,
                device_index,
                app,
            })
        }
        _ => None,
    }
}

pub fn execute_plugin_window(cmd: &PluginWindowCmd, runtime: &Runtime) -> Option<ExitCode> {
    let (name, args): (&str, Value) = match cmd {
        PluginWindowCmd::Toggle { device, app } => (
            "plugin-window toggle",
            json!({ "device": device, "app": app }),
        ),
        PluginWindowCmd::Open {
            track_index,
            device_index,
            app,
        } => (
            "plugin-window open",
            json!({
                "track_index": track_index,
                "device_index": device_index,
                "app": app,
            }),
        ),
    };

    execute_command(runtime, name, args, || {
        if runtime.headless {
            return Err(AppError::invalid_argument(
                "plugin-window requires a visible Live window and cannot run in --headless mode",
                "Re-run without --headless, or use offline 'set plugins params/configure/preset'.",
            )
            .into());
        }
        let result = match cmd {
            PluginWindowCmd::Toggle { device, app } => toggle_plugin_window(device, app)?,
            PluginWindowCmd::Open {
                track_index,
                device_index,
                app,
            } => {
                let mut client = runtime.client()?;
                let track = require_non_negative("track", *track_index, TRACK_INDEX_HINT)?;
                let device = require_non_negative("device", *device_index, DEVICE_INDEX_HINT)?;
                open_plugin_window(&mut client, track, device, app)?
            }
        };
        Ok(Executed {
            result,
            human: None,
        })
    })
}

pub fn parse_screenshot(args: &[String]) -> Option<ScreenshotCmd> {
    let parsed = scan_args(args, &[], &["--path", "--region", "--window"])?;
    if !parsed.positionals.is_empty() {
        return None;
    }
    Some(ScreenshotCmd {
        path: parsed.get_value("--path").map(str::to_string),
        region: parsed.get_value("--region").map(str::to_string),
        window: parsed.get_value("--window").map(str::to_string),
    })
}

pub fn execute_screenshot(cmd: &ScreenshotCmd, runtime: &Runtime) -> Option<ExitCode> {
    let args_path = cmd.path.as_deref().map(pystr::path_str);
    let args = json!({
        "path": args_path,
        "region": cmd.region,
        "window": cmd.window,
    });
    execute_command(runtime, "screenshot", args, || {
        let result = capture_screenshot(
            cmd.path.as_deref(),
            cmd.region.as_deref(),
            cmd.window.as_deref(),
        )?;
        Ok(Executed {
            result,
            human: None,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parses_valid_gui_commands() {
        assert!(matches!(
            parse_live_dialog(&words("status")),
            Some(LiveDialogCmd::Status)
        ));
        assert!(matches!(
            parse_live_dialog(&words("recover")),
            Some(LiveDialogCmd::Recover)
        ));
        assert!(matches!(
            parse_live_menu(&words("group 0 2")),
            Some(LiveMenuCmd::Group { first: 0, last: 2 })
        ));
        assert!(matches!(
            parse_live_menu(&words("flatten 1 --yes")),
            Some(LiveMenuCmd::Flatten {
                track: 1,
                yes: true
            })
        ));
        assert!(matches!(
            parse_live_menu(&words("list [Edit]")),
            Some(LiveMenuCmd::List { menu: Some(_) })
        ));
        assert!(matches!(
            parse_live_menu(&words("run Edit Duplicate --track 1")),
            Some(LiveMenuCmd::Run {
                track: Some(1),
                yes: false,
                ..
            })
        ));
        assert!(matches!(
            parse_live_set(&words("save")),
            Some(LiveSetCmd::Save)
        ));
        assert!(matches!(
            parse_live_set(&words("hide")),
            Some(LiveSetCmd::Hide)
        ));
        assert!(matches!(
            parse_live_set(&words(
                "start --headless --path ~/Music/Idea.als --recover --yes"
            )),
            Some(LiveSetCmd::Start {
                headless: true,
                path: Some(_),
                recover: true,
                yes: true,
                ..
            })
        ));
        assert!(matches!(
            parse_live_set(&words("open ~/Music/Idea.als")),
            Some(LiveSetCmd::Open {
                recover: false,
                yes: false,
                app,
                ..
            }) if app == DEFAULT_APP
        ));
        assert!(matches!(
            parse_live_set(&words("open Idea.als --recover --live-app Live-Intro")),
            Some(LiveSetCmd::Open {
                recover: true,
                app,
                ..
            }) if app == "Live-Intro"
        ));
        assert!(matches!(
            parse_live_set(&words("restart --save --yes")),
            Some(LiveSetCmd::Restart {
                save: true,
                yes: true,
                ..
            })
        ));
        assert!(matches!(
            parse_plugin_window(&words("toggle --device Silk")),
            Some(PluginWindowCmd::Toggle { .. })
        ));
        assert!(matches!(
            parse_plugin_window(&words("open --track-index 2 --device-index 1")),
            Some(PluginWindowCmd::Open {
                track_index: 2,
                device_index: 1,
                ..
            })
        ));
        assert!(parse_screenshot(&words("--region 0,0,1440,900 --path /tmp/a.png")).is_some());
    }

    #[test]
    fn crash_recovery_is_left_open_without_an_explicit_choice() {
        assert_eq!(recovery_answer(false, false), None);
        assert_eq!(recovery_answer(true, false), Some(true));
        assert_eq!(recovery_answer(true, true), Some(true));
        assert_eq!(recovery_answer(false, true), Some(false));
    }

    #[test]
    fn leaves_help_usage_errors_and_unknown_flags_to_original() {
        assert!(parse_live_dialog(&[]).is_none());
        assert!(parse_live_dialog(&words("status --help")).is_none());
        assert!(parse_live_menu(&words("unfreeze -7")).is_none());
        assert!(parse_live_menu(&words("bounce -7 --yes")).is_none());
        assert!(parse_live_menu(&words("flatten 0 -y")).is_none());
        assert!(parse_live_set(&words("open")).is_none());
        assert!(parse_live_set(&words("hide extra")).is_none());
        assert!(parse_live_set(&words("start --unknown")).is_none());
        assert!(parse_live_set(&words("restart -y")).is_none());
        assert!(parse_plugin_window(&words("toggle")).is_none());
        assert!(parse_plugin_window(&words("open --track-index 0")).is_none());
        assert!(parse_screenshot(&words("--app Live")).is_none());
        assert!(parse_screenshot(&words("--help")).is_none());
        assert!(parse_screenshot(&words("extra")).is_none());
    }
}
