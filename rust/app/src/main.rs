mod arrangement_cmds;
mod assets;
mod atomic_file;
mod audio_engine;
mod batch_cmds;
mod browser_cmds;
mod capabilities;
mod cli_surface;
mod client;
mod clip_cmds;
mod clip_theory;
mod command_registry;
mod commands;
mod compact;
mod completion;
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

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = Vec::new();
    for arg in std::env::args_os().skip(1) {
        let Some(text) = arg.to_str() else {
            let err = errors::AppError::invalid_argument(
                "CLI arguments must be valid UTF-8",
                "Pass valid UTF-8 arguments.",
            );
            output::emit_human_error(&err);
            return ExitCode::from(errors::ExitCode::InvalidArgument as u8);
        };
        args.push(text.to_string());
    }
    runtime::run(&args)
}
