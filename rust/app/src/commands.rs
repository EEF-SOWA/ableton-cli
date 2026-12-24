//! The ported commands, as in `commands/setup.py`, `commands/shortcuts.py`, and `commands/plugins.py`.

use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::{self, Scalar};
use crate::doctor;
use crate::errors::{AppError, ExitCode as AppExitCode, Stop};
use crate::installer;
use crate::output;
use crate::plugins;
use crate::pystr::{self, IntParse};
use crate::runtime::{Runtime, execute_command, execute_command_resolved};
use crate::shortcuts;

const DEFAULT_LIVE_APP: &str = "Ableton Live 12 Suite";
const DEFAULT_RESTART_GRACE_SECONDS: f64 = 10.0;

pub struct Executed {
    pub result: serde_json::Map<String, Value>,
    /// What the human output prints instead of the generic `OK:` block.
    pub human: Option<String>,
}

pub enum Command {
    Transport(crate::transport_cmds::Transport),
    Song(crate::song_cmds::Song),
    Tracks(crate::tracks_cmds::Tracks),
    Mixer(crate::mixer_cmds::Mixer),
    Master(crate::master_cmds::Master),
    Scenes(crate::scenes_cmds::Scenes),
    ReturnTracks(crate::return_tracks_cmds::ReturnTracks),
    ReturnTrack(crate::return_tracks_cmds::ReturnTrack),
    DeviceFamily(crate::device_family_cmds::DeviceFamilyCommand),
    LomGroup(crate::lom_cmds::LomGroup),
    Track(crate::track_cmds::Track),
    Session(crate::session_cmds::Session),
    Browser(crate::browser_cmds::Browser),
    Device(crate::device_cmds::Device),
    Arrangement(crate::arrangement_cmds::Arrangement),
    Clip(crate::clip_cmds::Clip),
    Batch(crate::batch_cmds::Batch),
    Audio(crate::audio_engine::cmds::AudioEngineCmd),
    AudioManifest(crate::remix_cmds::AudioManifestCmd),
    Remix(crate::remix_cmds::RemixCmd),
    Set(crate::liveset_cmds::SetCommand),
    LiveDialog(crate::gui_cmds::LiveDialogCmd),
    LiveMenu(crate::gui_cmds::LiveMenuCmd),
    LiveSet(crate::gui_cmds::LiveSetCmd),
    PluginWindow(crate::gui_cmds::PluginWindowCmd),
    Screenshot(crate::gui_cmds::ScreenshotCmd),
    ConfigInit {
        dry_run: bool,
    },
    ConfigShow,
    ConfigSet {
        key: String,
        value: String,
    },
    Shortcuts {
        query: Option<String>,
        section: Option<String>,
        limit: Option<usize>,
    },
    Ping,
    WaitReady {
        max_wait_ms: i64,
        interval_ms: i64,
    },
    Doctor,
    InstallRemoteScript {
        yes: bool,
        dry_run: bool,
        verify: bool,
        restart_live: bool,
        no_recover: bool,
        grace_seconds: f64,
        app: String,
    },
    InstallSkill {
        yes: bool,
        dry_run: bool,
        target: String,
    },
    Completion,
    PluginsList,
    PluginsSync,
    PluginsInfo {
        name: String,
    },
    PluginsInstall {
        url: String,
        git_ref: Option<String>,
    },
    PluginsUpdate {
        name: String,
        git_ref: Option<String>,
    },
    PluginsUninstall {
        name: String,
    },
}

/// Parses the command's own arguments. Anything the original's parser would treat as a usage
/// error or help request returns `None`, so the original reports it.
pub fn parse(name: &str, args: &[String]) -> Option<Command> {
    match (name, args) {
        ("transport", rest) => crate::transport_cmds::parse(rest).map(Command::Transport),
        ("song", rest) => crate::song_cmds::parse(rest).map(Command::Song),
        ("tracks", rest) => crate::tracks_cmds::parse(rest).map(Command::Tracks),
        ("mixer", rest) => crate::mixer_cmds::parse(rest).map(Command::Mixer),
        ("master", rest) => crate::master_cmds::parse(rest).map(Command::Master),
        ("scenes", rest) => crate::scenes_cmds::parse(rest).map(Command::Scenes),
        ("return-tracks", rest) => {
            crate::return_tracks_cmds::parse_tracks(rest).map(Command::ReturnTracks)
        }
        ("return-track", rest) => {
            crate::return_tracks_cmds::parse_track(rest).map(Command::ReturnTrack)
        }
        ("effect", rest) => {
            crate::device_family_cmds::parse(crate::device_family_cmds::Family::Effect, rest)
                .map(Command::DeviceFamily)
        }
        ("synth", rest) => {
            crate::device_family_cmds::parse(crate::device_family_cmds::Family::Synth, rest)
                .map(Command::DeviceFamily)
        }
        ("lom", rest) => crate::lom_cmds::parse_lom(rest).map(Command::LomGroup),
        ("arrange", rest) => crate::lom_cmds::parse_arrange(rest).map(Command::LomGroup),
        ("clip-edit", rest) => crate::lom_cmds::parse_clip_edit(rest).map(Command::LomGroup),
        ("rack", rest) => crate::lom_cmds::parse_rack(rest).map(Command::LomGroup),
        ("view", rest) => crate::lom_cmds::parse_view(rest).map(Command::LomGroup),
        ("record", rest) => crate::lom_cmds::parse_record(rest).map(Command::LomGroup),
        ("track", rest) => crate::track_cmds::parse(rest).map(Command::Track),
        ("session", rest) => crate::session_cmds::parse(rest).map(Command::Session),
        ("browser", rest) => crate::browser_cmds::parse(rest).map(Command::Browser),
        ("device", rest) => crate::device_cmds::parse(rest).map(Command::Device),
        ("arrangement", rest) => crate::arrangement_cmds::parse(rest).map(Command::Arrangement),
        ("clip", rest) => crate::clip_cmds::parse(rest).map(Command::Clip),
        ("batch", rest) => crate::batch_cmds::parse(rest).map(Command::Batch),
        ("audio", rest) => crate::audio_engine::cmds::parse(rest)
            .map(Command::Audio)
            .or_else(|| crate::remix_cmds::parse_audio(rest).map(Command::AudioManifest)),
        ("remix", rest) => crate::remix_cmds::parse(rest).map(Command::Remix),
        ("set", rest) => crate::liveset_cmds::parse(rest).map(Command::Set),
        ("live-dialog", rest) => crate::gui_cmds::parse_live_dialog(rest).map(Command::LiveDialog),
        ("live-menu", rest) => crate::gui_cmds::parse_live_menu(rest).map(Command::LiveMenu),
        ("live-set", rest) => crate::gui_cmds::parse_live_set(rest).map(Command::LiveSet),
        ("plugin-window", rest) => {
            crate::gui_cmds::parse_plugin_window(rest).map(Command::PluginWindow)
        }
        ("screenshot", rest) => crate::gui_cmds::parse_screenshot(rest).map(Command::Screenshot),
        ("config", [sub, rest @ ..]) => match (sub.as_str(), rest) {
            ("init", []) => Some(Command::ConfigInit { dry_run: false }),
            ("init", [flag]) if flag == "--dry-run" => Some(Command::ConfigInit { dry_run: true }),
            ("show", []) => Some(Command::ConfigShow),
            ("set", [key, value])
                if !crate::remote::is_option_like(key) && !crate::remote::is_option_like(value) =>
            {
                Some(Command::ConfigSet {
                    key: key.clone(),
                    value: value.clone(),
                })
            }
            _ => None,
        },
        ("shortcuts", options) => parse_shortcuts(options),
        ("ping", []) => Some(Command::Ping),
        ("wait-ready", options) => parse_wait_ready(options),
        ("doctor", []) => Some(Command::Doctor),
        ("install-remote-script", options) => parse_install_remote_script(options),
        ("install-skill", options) => parse_install_skill(options),
        ("completion", []) => Some(Command::Completion),
        ("plugins", [sub, rest @ ..]) => match (sub.as_str(), rest) {
            ("list", []) => Some(Command::PluginsList),
            ("sync", []) => Some(Command::PluginsSync),
            ("info", [plugin_name]) if !crate::remote::is_option_like(plugin_name) => {
                Some(Command::PluginsInfo {
                    name: plugin_name.clone(),
                })
            }
            ("install", options) => parse_plugin_ref_args(options)
                .map(|(url, git_ref)| Command::PluginsInstall { url, git_ref }),
            ("update", options) => parse_plugin_ref_args(options)
                .map(|(name, git_ref)| Command::PluginsUpdate { name, git_ref }),
            ("uninstall", [plugin_name]) if !crate::remote::is_option_like(plugin_name) => {
                Some(Command::PluginsUninstall {
                    name: plugin_name.clone(),
                })
            }
            _ => None,
        },
        _ => None,
    }
}

fn split_option(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) if name.starts_with("--") => (name, Some(value)),
        _ => (token, None),
    }
}

/// `plugins install URL [--ref REF]` and `plugins update NAME [--ref REF]`.
fn parse_plugin_ref_args(args: &[String]) -> Option<(String, Option<String>)> {
    let (mut target, mut git_ref) = (None, None);
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        match split_option(token) {
            ("--ref", Some(value)) => git_ref = Some(value.to_string()),
            ("--ref", None) => git_ref = Some(tokens.next()?.clone()),
            _ if crate::remote::is_option_like(token) || target.is_some() => return None,
            _ => target = Some(token.clone()),
        }
    }
    Some((target?, git_ref))
}

fn parse_shortcuts(args: &[String]) -> Option<Command> {
    let (mut query, mut section, mut limit) = (None, None, None);
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline_value) = split_option(token);
        if !matches!(name, "--query" | "-q" | "--section" | "--limit") {
            return None;
        }
        let value = match inline_value {
            Some(value) => value.to_string(),
            None => tokens.next()?.clone(),
        };
        match name {
            "--query" | "-q" => query = Some(value),
            "--section" => section = Some(value),
            _ => match pystr::parse_int(&value) {
                IntParse::Value(count) if count >= 1 => limit = usize::try_from(count).ok(),
                _ => return None,
            },
        }
    }
    Some(Command::Shortcuts {
        query,
        section,
        limit,
    })
}

fn parse_wait_ready(args: &[String]) -> Option<Command> {
    let mut max_wait_ms: i64 = 60000;
    let mut interval_ms: i64 = 250;
    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline_value) = split_option(token);
        if !matches!(name, "--max-wait-ms" | "--interval-ms") {
            return None;
        }
        let value = match inline_value {
            Some(value) => value,
            None => tokens.next()?.as_str(),
        };
        let IntParse::Value(number) = pystr::parse_int(value) else {
            return None;
        };
        match name {
            "--max-wait-ms" => max_wait_ms = number,
            "--interval-ms" => interval_ms = number,
            _ => return None,
        }
    }
    Some(Command::WaitReady {
        max_wait_ms,
        interval_ms,
    })
}

fn parse_install_remote_script(args: &[String]) -> Option<Command> {
    let mut yes = false;
    let mut dry_run = false;
    let mut verify = false;
    let mut restart_live = false;
    let mut no_recover = false;
    let mut grace_seconds = DEFAULT_RESTART_GRACE_SECONDS;
    let mut app = DEFAULT_LIVE_APP.to_string();

    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline_value) = split_option(token);
        match (name, inline_value) {
            ("--yes" | "-y", None) => yes = true,
            ("--dry-run", None) => dry_run = true,
            ("--verify", None) => verify = true,
            ("--restart-live", None) => restart_live = true,
            ("--no-recover", None) => no_recover = true,
            ("--restart-grace-seconds", _) => {
                let raw = match inline_value {
                    Some(v) => v,
                    None => tokens.next()?.as_str(),
                };
                let parsed: f64 = raw.trim().parse().ok()?;
                if !parsed.is_finite() {
                    return None;
                }
                grace_seconds = parsed;
            }
            ("--live-app", _) => {
                let raw = match inline_value {
                    Some(v) => v.to_string(),
                    None => tokens.next()?.clone(),
                };
                app = raw;
            }
            _ => return None,
        }
    }

    Some(Command::InstallRemoteScript {
        yes,
        dry_run,
        verify,
        restart_live,
        no_recover,
        grace_seconds,
        app,
    })
}

fn parse_install_skill(args: &[String]) -> Option<Command> {
    let mut yes = false;
    let mut dry_run = false;
    let mut target = "codex".to_string();

    let mut tokens = args.iter();
    while let Some(token) = tokens.next() {
        let (name, inline_value) = split_option(token);
        match (name, inline_value) {
            ("--yes" | "-y", None) => yes = true,
            ("--dry-run", None) => dry_run = true,
            ("--target", _) => {
                target = match inline_value {
                    Some(v) => v.to_string(),
                    None => tokens.next()?.clone(),
                };
            }
            _ => return None,
        }
    }

    Some(Command::InstallSkill {
        yes,
        dry_run,
        target,
    })
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

pub fn execute(command: &Command, runtime: &Runtime) -> Option<ExitCode> {
    let config_path = &runtime.settings.config_path;
    match command {
        Command::Transport(transport) => crate::transport_cmds::execute(transport, runtime),
        Command::Song(song) => crate::song_cmds::execute(song, runtime),
        Command::Tracks(tracks) => crate::tracks_cmds::execute(tracks, runtime),
        Command::Mixer(mixer) => crate::mixer_cmds::execute(mixer, runtime),
        Command::Master(master) => crate::master_cmds::execute(master, runtime),
        Command::Scenes(scenes) => crate::scenes_cmds::execute(scenes, runtime),
        Command::ReturnTracks(tracks) => crate::return_tracks_cmds::execute_tracks(tracks, runtime),
        Command::ReturnTrack(track) => crate::return_tracks_cmds::execute_track(track, runtime),
        Command::DeviceFamily(df) => crate::device_family_cmds::execute(df, runtime),
        Command::LomGroup(lom) => crate::lom_cmds::execute(lom, runtime),
        Command::Track(track) => crate::track_cmds::execute(track, runtime),
        Command::Session(session) => crate::session_cmds::execute(session, runtime),
        Command::Browser(browser) => crate::browser_cmds::execute(browser, runtime),
        Command::Device(device) => crate::device_cmds::execute(device, runtime),
        Command::Arrangement(arr) => crate::arrangement_cmds::execute(arr, runtime),
        Command::Clip(clip) => crate::clip_cmds::execute(clip, runtime),
        Command::Batch(batch) => crate::batch_cmds::execute(batch, runtime),
        Command::Audio(audio) => crate::audio_engine::cmds::execute(audio, runtime),
        Command::AudioManifest(audio_cmd) => crate::remix_cmds::execute_audio(audio_cmd, runtime),
        Command::Remix(remix_cmd) => crate::remix_cmds::execute(remix_cmd, runtime),
        Command::Set(set_cmd) => crate::liveset_cmds::execute(set_cmd, runtime),
        Command::LiveDialog(cmd) => crate::gui_cmds::execute_live_dialog(cmd, runtime),
        Command::LiveMenu(cmd) => crate::gui_cmds::execute_live_menu(cmd, runtime),
        Command::LiveSet(cmd) => crate::gui_cmds::execute_live_set(cmd, runtime),
        Command::PluginWindow(cmd) => crate::gui_cmds::execute_plugin_window(cmd, runtime),
        Command::Screenshot(cmd) => crate::gui_cmds::execute_screenshot(cmd, runtime),
        Command::ConfigInit { dry_run } => {
            let args = json!({ "path": config_path, "dry_run": dry_run });
            execute_command(runtime, "config init", args, || {
                if !dry_run {
                    require_writable(runtime, "config init")?;
                }
                let result = config::init_config_file(config_path, *dry_run)?;
                Ok(Executed {
                    result,
                    human: None,
                })
            })
        }
        Command::ConfigShow => execute_command(runtime, "config show", json!({}), || {
            Ok(Executed {
                result: runtime.settings.to_public_dict(),
                human: None,
            })
        }),
        Command::ConfigSet { key, value } => {
            let args = json!({ "key": key, "value": shown_config_value(key, value) });
            execute_command(runtime, "config set", args, || {
                require_writable(runtime, "config set")?;
                let (config_key, scalar) = parse_set_value(key, value)?;
                let result = config::update_config_value(config_path, &config_key, scalar)?;
                Ok(Executed {
                    result,
                    human: None,
                })
            })
        }
        Command::Shortcuts {
            query,
            section,
            limit,
        } => {
            let args = json!({ "query": query, "section": section, "limit": limit });
            execute_command(runtime, "shortcuts", args, || {
                let found =
                    shortcuts::search_shortcuts(query.as_deref(), section.as_deref(), *limit);
                Ok(Executed {
                    result: found.to_object(),
                    human: Some(found.format_human()),
                })
            })
        }
        Command::Ping => execute_command(runtime, "ping", json!({}), || {
            let start = Instant::now();
            let mut client = runtime.client()?;
            let result = client.ping()?;
            let rtt_ms = round3(start.elapsed().as_secs_f64() * 1000.0);
            let get = |k: &str| result.get(k).cloned().unwrap_or(Value::Null);
            Ok(Executed {
                result: output::object(json!({
                    "host": runtime.settings.host,
                    "port": runtime.settings.port,
                    "protocol_version": get("protocol_version"),
                    "remote_script_version": get("remote_script_version"),
                    "supported_commands": get("supported_commands"),
                    "command_set_hash": get("command_set_hash"),
                    "api_support": get("api_support"),
                    "rtt_ms": rtt_ms,
                })),
                human: None,
            })
        }),
        Command::WaitReady {
            max_wait_ms,
            interval_ms,
        } => {
            let args = json!({ "max_wait_ms": max_wait_ms, "interval_ms": interval_ms });
            execute_command(runtime, "wait-ready", args, || {
                if *max_wait_ms <= 0 {
                    return Err(AppError::invalid_argument(
                        format!("max_wait_ms must be > 0, got {max_wait_ms}"),
                        "Use a positive --max-wait-ms value.",
                    )
                    .into());
                }
                if *interval_ms <= 0 {
                    return Err(AppError::invalid_argument(
                        format!("interval_ms must be > 0, got {interval_ms}"),
                        "Use a positive --interval-ms value.",
                    )
                    .into());
                }
                let mut client = runtime.client()?;
                let started = Instant::now();
                let mut attempts: u64 = 0;
                loop {
                    attempts += 1;
                    match client.ping() {
                        Ok(ping_result) => {
                            let elapsed_ms = round3(started.elapsed().as_secs_f64() * 1000.0);
                            return Ok(Executed {
                                result: output::object(json!({
                                    "ready": true,
                                    "attempts": attempts,
                                    "elapsed_ms": elapsed_ms,
                                    "protocol_version": ping_result.get("protocol_version").cloned().unwrap_or(Value::Null),
                                    "remote_script_version": ping_result.get("remote_script_version").cloned().unwrap_or(Value::Null),
                                })),
                                human: None,
                            });
                        }
                        Err(exc) => {
                            let elapsed_raw = started.elapsed().as_secs_f64() * 1000.0;
                            if elapsed_raw >= *max_wait_ms as f64 {
                                let rounded = round3(elapsed_raw);
                                let timeout_message = format!(
                                    "Timed out waiting for Ableton readiness after {}ms",
                                    pystr::format_py_float(rounded)
                                );
                                let hint = exc.hint.clone().unwrap_or_else(|| {
                                    "Start Ableton Live and enable the Remote Script, then retry."
                                        .to_string()
                                });
                                let details = output::object(json!({
                                    "attempts": attempts,
                                    "elapsed_ms": rounded,
                                    "last_error": exc.to_payload(),
                                }));
                                return Err(AppError::with_code(
                                    "TIMEOUT",
                                    timeout_message,
                                    Some(hint),
                                    AppExitCode::Timeout,
                                    Some(details),
                                )
                                .into());
                            }
                            thread::sleep(Duration::from_millis(*interval_ms as u64));
                        }
                    }
                }
            })
        }
        Command::Doctor => execute_command(runtime, "doctor", json!({}), || {
            let health = plugins::plugin_health(runtime.plugins_enabled)?;
            let result = doctor::run_doctor(&runtime.settings, &runtime.platform_paths, &health);
            let human = doctor::format_doctor_human(&result);
            Ok(Executed {
                result,
                human: Some(human),
            })
        }),
        Command::InstallRemoteScript {
            yes,
            dry_run,
            verify,
            restart_live,
            no_recover,
            grace_seconds,
            app,
        } => {
            let args = json!({
                "yes": yes,
                "dry_run": dry_run,
                "verify": verify,
                "restart_live": restart_live,
                "grace_seconds": grace_seconds,
                "app": app,
            });
            execute_command(runtime, "install-remote-script", args, || {
                if !dry_run {
                    require_writable(runtime, "install-remote-script")?;
                }
                if *no_recover && !restart_live {
                    return Err(AppError::invalid_argument(
                        "--no-recover only applies with --restart-live.",
                        "Add --restart-live, or drop --no-recover.",
                    )
                    .into());
                }
                if *restart_live && !yes {
                    return Err(AppError::invalid_argument(
                        "--restart-live quits Live and requires --yes.",
                        "Add --yes to confirm the Live restart.",
                    )
                    .into());
                }
                let mut result =
                    installer::install_remote_script(*dry_run, *yes, &runtime.platform_paths)?;
                if *restart_live && !dry_run {
                    let mut recover_fn = || {
                        crate::gui::live_dialog::wait_and_recover(45.0, 15.0, !*no_recover, true)
                    };
                    let restart_result = crate::gui::live_restart::restart_live(
                        app,
                        *grace_seconds,
                        None,
                        Some(&mut recover_fn),
                        runtime.headless,
                        true,
                    )?;
                    if runtime.headless {
                        crate::gui::live_set::hide_best_effort();
                    }
                    result.insert("restart".to_string(), Value::Object(restart_result));
                }
                if *verify {
                    let health = plugins::plugin_health(runtime.plugins_enabled)?;
                    let doctor_result =
                        doctor::run_doctor(&runtime.settings, &runtime.platform_paths, &health);
                    result.insert("verification".to_string(), Value::Object(doctor_result));
                }
                Ok(Executed {
                    result,
                    human: None,
                })
            })
        }
        Command::InstallSkill {
            yes,
            dry_run,
            target,
        } => {
            let normalized_target = pystr::strip(target).to_lowercase();
            let args = json!({
                "yes": yes,
                "dry_run": dry_run,
                "target": normalized_target,
            });
            execute_command(runtime, "install-skill", args, || {
                if !dry_run {
                    require_writable(runtime, "install-skill")?;
                }
                let result = installer::install_skill(
                    *dry_run,
                    *yes,
                    &runtime.platform_paths,
                    &normalized_target,
                )?;
                Ok(Executed {
                    result,
                    human: None,
                })
            })
        }
        Command::Completion => execute_command(runtime, "completion", json!({}), || {
            Ok(Executed {
                result: output::object(json!({
                    "message": "Use --install-completion or --show-completion for shell completion."
                })),
                human: None,
            })
        }),
        Command::PluginsList => execute_command(runtime, "plugins list", json!({}), || {
            let manifest_path = plugins::plugin_manifest_path()?;
            match plugins::read_manifest(&manifest_path)? {
                Ok(entries) => Ok(Executed {
                    result: output::object(json!({
                        "enabled": runtime.plugins_enabled,
                        "api_version": plugins::PLUGIN_API_VERSION,
                        "manifest_path": manifest_path,
                        "plugins": entries
                            .iter()
                            .map(|entry| plugins::listing_entry(runtime.plugins_enabled, entry))
                            .collect::<Vec<_>>(),
                    })),
                    human: None,
                }),
                Err(err) => Err(err.into()),
            }
        }),
        Command::PluginsSync => execute_command(runtime, "plugins sync", json!({}), || {
            require_writable(runtime, "plugins sync")?;
            let manifest_path = plugins::plugin_manifest_path()?;
            match plugins::read_manifest(&manifest_path)? {
                Ok(entries) if entries.is_empty() => Ok(Executed {
                    result: output::object(json!({ "plugins": [] })),
                    human: None,
                }),
                Ok(_) => Err(plugins::not_implemented("plugins sync", "install").into()),
                Err(err) => Err(err.into()),
            }
        }),
        Command::PluginsInfo { name } => {
            let args = json!({ "name": name });
            execute_command(runtime, "plugins info", args, || {
                let manifest_path = plugins::plugin_manifest_path()?;
                match plugins::read_manifest(&manifest_path)? {
                    Ok(entries) => match entries.iter().find(|entry| entry.name == *name) {
                        Some(entry) => Ok(Executed {
                            result: output::object(plugins::listing_entry(
                                runtime.plugins_enabled,
                                entry,
                            )),
                            human: None,
                        }),
                        None => Err(AppError::invalid_argument(
                            format!(
                                "No plugin named '{name}' is installed or recorded in the manifest"
                            ),
                            "Run 'ableton-cli plugins list' to see plugin names.",
                        )
                        .into()),
                    },
                    Err(err) => Err(err.into()),
                }
            })
        }
        Command::PluginsInstall { url, git_ref } => execute_command_resolved(
            runtime,
            "plugins install",
            json!({ "url": url, "ref": git_ref }),
            || {
                let (source, rev) = plugins::pin_source(url, git_ref.as_deref())?;
                Ok(json!({ "url": url, "ref": git_ref, "source": source, "rev": rev }))
            },
            |args| {
                require_writable(runtime, "plugins install")?;
                let source = args["source"].as_str().unwrap_or_default();
                let manifest = plugins::read_manifest(&plugins::plugin_manifest_path()?)??;
                if let Some(existing) = manifest
                    .iter()
                    .find(|entry| plugins::same_repository(&entry.source, source))
                {
                    return Err(AppError::invalid_argument(
                        format!(
                            "{} is already installed as plugin '{}'",
                            existing.source, existing.name
                        ),
                        &format!(
                            "Run 'ableton-cli plugins update {}' to change its ref.",
                            existing.name
                        ),
                    )
                    .into());
                }
                Err(plugins::not_implemented("plugins install", "install").into())
            },
        ),
        Command::PluginsUpdate { name, git_ref } => execute_command_resolved(
            runtime,
            "plugins update",
            json!({ "name": name, "ref": git_ref }),
            || {
                let entry = plugins::managed_entry(name)?;
                let wanted = git_ref.as_deref().or(entry.requested_ref.as_deref());
                let (source, rev) = plugins::pin_source(&entry.source, wanted)?;
                Ok(json!({ "name": name, "ref": git_ref, "source": source, "rev": rev }))
            },
            |_| {
                require_writable(runtime, "plugins update")?;
                Err(plugins::not_implemented("plugins update", "update").into())
            },
        ),
        Command::PluginsUninstall { name } => execute_command(
            runtime,
            "plugins uninstall",
            json!({ "name": name }),
            || {
                require_writable(runtime, "plugins uninstall")?;
                plugins::parse_github_url(&plugins::managed_entry(name)?.source)?;
                Err(plugins::not_implemented("plugins uninstall", "uninstall").into())
            },
        ),
    }
}

/// Blocks a command that writes outside the Ableton client.
fn require_writable(runtime: &Runtime, command: &str) -> Result<(), Stop> {
    if runtime.read_only {
        return Err(AppError::read_only_violation(command).into());
    }
    Ok(())
}

/// An unknown key may be a misspelled auth_token, so only known plain keys show their value.
fn shown_config_value<'a>(key: &str, value: &'a str) -> &'a str {
    match pystr::strip(key).to_lowercase().replace('-', "_").as_str() {
        "host" | "port" | "timeout_ms" | "protocol_version" | "log_level" => value,
        _ => "***",
    }
}

fn parse_set_value(raw_key: &str, raw_value: &str) -> Result<(String, Scalar), Stop> {
    let value = pystr::strip(raw_value);
    if value.is_empty() {
        return Err(AppError::invalid_argument(
            "value must not be empty".to_string(),
            "Pass a non-empty value.",
        )
        .into());
    }
    // Unicode lowercase as Python's `lower()`, so non-ASCII keys reach the unsupported-key error.
    let key = pystr::strip(raw_key).to_lowercase().replace('-', "_");
    match key.as_str() {
        "host" | "auth_token" => Ok((key, Scalar::Str(value.to_string()))),
        "port" | "timeout_ms" | "protocol_version" => match pystr::parse_int(value) {
            IntParse::Value(number) => Ok((key, Scalar::Int(number))),
            IntParse::Invalid => {
                let shown = pystr::repr_str(raw_value);
                Err(AppError::invalid_argument(
                    format!("value for {key} must be an integer, got {shown}"),
                    &format!("Pass an integer value for '{key}'."),
                )
                .into())
            }
            IntParse::Unsupported => Err(Stop::Fallback),
        },
        _ => Err(AppError::invalid_argument(
            format!("unsupported config key: {raw_key}"),
            "Use one of: host, port, timeout_ms, protocol_version, auth_token.",
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn config_set_shows_only_known_plain_values() {
        for key in [
            "host",
            " Timeout-MS ",
            "log_level",
            "port",
            "protocol-version",
        ] {
            assert_eq!(shown_config_value(key, "v"), "v", "{key}");
        }
        for key in ["auth_token", "auth-token", "auth_tokn", ""] {
            assert_eq!(shown_config_value(key, "v"), "***", "{key}");
        }
    }

    #[test]
    fn config_set_rejects_non_ascii_integers() {
        assert!(matches!(
            parse_set_value("port", "1½"),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT"
                && e.message == "value for port must be an integer, got '1½'"
        ));
    }

    #[test]
    fn parse_accepts_the_documented_forms() {
        assert!(matches!(
            parse("config", &words("init --dry-run")),
            Some(Command::ConfigInit { dry_run: true })
        ));
        assert!(matches!(
            parse("shortcuts", &words("-q play --section=Transport --limit 3")),
            Some(Command::Shortcuts {
                query: Some(_),
                section: Some(_),
                limit: Some(3)
            })
        ));
        assert!(matches!(parse("ping", &[]), Some(Command::Ping)));
        assert!(matches!(parse("doctor", &[]), Some(Command::Doctor)));
        assert!(matches!(
            parse("wait-ready", &words("--max-wait-ms 5000 --interval-ms=100")),
            Some(Command::WaitReady {
                max_wait_ms: 5000,
                interval_ms: 100
            })
        ));
        assert!(matches!(
            parse("install-remote-script", &words("--yes --verify --dry-run")),
            Some(Command::InstallRemoteScript {
                yes: true,
                dry_run: true,
                verify: true,
                ..
            })
        ));
        assert!(matches!(
            parse("install-skill", &words("--target claude -y")),
            Some(Command::InstallSkill {
                yes: true,
                dry_run: false,
                ..
            })
        ));
        assert!(matches!(
            parse("completion", &[]),
            Some(Command::Completion)
        ));
        assert!(matches!(
            parse("plugins", &words("list")),
            Some(Command::PluginsList)
        ));
        assert!(matches!(
            parse("plugins", &words("sync")),
            Some(Command::PluginsSync)
        ));
        let Some(Command::PluginsInstall { url, git_ref }) =
            parse("plugins", &words("install --ref=v1 https://github.com/a/b"))
        else {
            panic!("plugins install");
        };
        assert_eq!(
            (url.as_str(), git_ref.as_deref()),
            ("https://github.com/a/b", Some("v1"))
        );
        // Click takes the next token as the value even when it looks like an option.
        let Some(Command::PluginsUpdate { name, git_ref }) =
            parse("plugins", &words("update demo --ref -x"))
        else {
            panic!("plugins update");
        };
        assert_eq!((name.as_str(), git_ref.as_deref()), ("demo", Some("-x")));
        assert!(matches!(
            parse("plugins", &words("uninstall demo")),
            Some(Command::PluginsUninstall { .. })
        ));
    }

    #[test]
    fn parse_leaves_usage_errors_and_help_to_the_original() {
        for (name, line) in [
            ("config", ""),
            ("config", "show extra"),
            ("config", "set port -5"),
            ("config", "init --help"),
            ("shortcuts", "--limit 0"),
            ("shortcuts", "--limit abc"),
            ("shortcuts", "extra"),
            ("shortcuts", "--query"),
            ("shortcuts", "-qplay"),
            ("doctor", "--output json"),
            ("ping", "extra"),
            ("plugins", "unknown"),
            ("plugins", "install"),
            ("plugins", "install a b"),
            ("plugins", "install a --ref"),
            ("plugins", "install --help"),
            ("plugins", "update -x"),
            ("plugins", "uninstall"),
            ("plugins", "uninstall a --ref x"),
        ] {
            assert!(parse(name, &words(line)).is_none(), "{name} {line}");
        }
    }

    #[test]
    fn set_value_normalizes_the_key_and_validates_the_value() {
        let (key, value) = parse_set_value(" Timeout-MS ", " 250 ").ok().unwrap();
        assert_eq!(key, "timeout_ms");
        assert!(matches!(value, Scalar::Int(250)));
        // Kelvin sign lowercases to `k` in Python too.
        let (key, _) = parse_set_value("AUTH_TO\u{212A}EN", "t").ok().unwrap();
        assert_eq!(key, "auth_token");
        for (key, value, message) in [
            ("port", "  ", "value must not be empty"),
            (
                "port",
                "x'y",
                "value for port must be an integer, got \"x'y\"",
            ),
            ("nope", "1", "unsupported config key: nope"),
            ("포트", "1", "unsupported config key: 포트"),
        ] {
            match parse_set_value(key, value) {
                Err(Stop::Error(error)) => assert_eq!(error.message, message),
                _ => panic!("expected an error for {key} {value}"),
            }
        }
    }
}
