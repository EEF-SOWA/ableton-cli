mod arrangement_cmds;
mod assets;
mod audio_engine;
mod batch_cmds;
mod browser_cmds;
mod capabilities;
mod cli;
mod client;
mod clip_cmds;
mod clip_theory;
mod command_registry;
mod commands;
mod compact;
mod config;
mod device_cmds;
mod device_family_cmds;
mod device_profiles;
mod doctor;
mod errors;
mod gui;
mod gui_cmds;
mod installer;
mod interrupt;
mod liveset;
mod liveset_cmds;
mod lom_cmds;
mod master_cmds;
mod mix_audit;
mod mixer_cmds;
mod notes;
mod original;
mod output;
mod platform_paths;
mod plugins;
mod pyjson;
mod pystr;
mod refs;
mod remix;
mod remix_cmds;
mod remote;
mod return_tracks_cmds;
mod runtime;
mod scenes_cmds;
mod session_cmds;
mod session_live;
mod shortcuts;
mod song_build;
mod song_cmds;
mod track_cmds;
mod tracks_cmds;
mod transport_cmds;
mod units;

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    original::report_fallbacks();
    let argv: Vec<OsString> = std::env::args_os().collect();
    let utf8_args: Option<Vec<String>> = argv[1..]
        .iter()
        .map(|arg| arg.to_str().map(str::to_string))
        .collect();
    if let Some(code) = utf8_args.as_deref().and_then(runtime::run) {
        return code;
    }
    if let Ok(matches) = cli::command().try_get_matches_from(&argv) {
        let (command, sub) = matches.subcommand().unwrap_or((cli::ROOT, &matches));
        if let Some(code) = units::dispatch(command, sub) {
            return code;
        }
    }
    original::run(&argv[1..])
}
