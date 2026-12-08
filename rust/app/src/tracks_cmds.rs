//! The `tracks` command group, as in `commands/tracks.py`.

use std::process::ExitCode;

use serde_json::json;

use crate::errors::AppError;
use crate::remote::{call, executed, parse_int_arg, parse_value_options};
use crate::runtime::{Runtime, execute_command};

pub enum Tracks {
    List,
    CreateMidi(i64),
    CreateAudio(i64),
    Delete(i64),
}

fn create_index(args: &[String]) -> Option<i64> {
    match parse_value_options(args, &["--index"])?[0].as_deref() {
        None => Some(-1),
        Some(text) => parse_int_arg(text, true),
    }
}

pub fn parse(args: &[String]) -> Option<Tracks> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["list"] => Some(Tracks::List),
        ["create", "midi", ..] => create_index(&args[2..]).map(Tracks::CreateMidi),
        ["create", "audio", ..] => create_index(&args[2..]).map(Tracks::CreateAudio),
        // a leading `-` makes click read the value as an option, so only plain digits go native
        ["delete", track] if !track.starts_with('-') => {
            parse_int_arg(track, false).map(Tracks::Delete)
        }
        _ => None,
    }
}

impl Tracks {
    fn name(&self) -> &'static str {
        match self {
            Self::List => "tracks list",
            Self::CreateMidi(_) => "tracks create midi",
            Self::CreateAudio(_) => "tracks create audio",
            Self::Delete(_) => "tracks delete",
        }
    }

    fn args(&self) -> serde_json::Value {
        match self {
            Self::List => json!({}),
            Self::CreateMidi(index) | Self::CreateAudio(index) => json!({ "index": index }),
            Self::Delete(track) => json!({ "track": track }),
        }
    }
}

pub fn execute(command: &Tracks, runtime: &Runtime) -> Option<ExitCode> {
    execute_command(runtime, command.name(), command.args(), || {
        let mut client = runtime.client()?;
        let client = &mut client;
        let result = match command {
            Tracks::List => call(client, "tracks_list", json!({}))?,
            Tracks::CreateMidi(index) | Tracks::CreateAudio(index) => {
                if *index < -1 {
                    return Err(AppError::invalid_argument(
                        format!("index must be >= -1, got {index}"),
                        "Use -1 for append or a non-negative insertion index.",
                    )
                    .into());
                }
                let remote = if matches!(command, Tracks::CreateMidi(_)) {
                    "create_midi_track"
                } else {
                    "create_audio_track"
                };
                call(client, remote, json!({ "index": index }))?
            }
            Tracks::Delete(track) => {
                if *track < 0 {
                    return Err(AppError::invalid_argument(
                        format!("track must be >= 0, got {track}"),
                        "Use a valid track index from 'tracks list'.",
                    )
                    .into());
                }
                call(client, "tracks_delete", json!({ "track": track }))?
            }
        };
        executed(result)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn parse_covers_the_group_and_declines_the_rest() {
        assert!(matches!(parse(&words("list")), Some(Tracks::List)));
        assert!(matches!(
            parse(&words("create midi")),
            Some(Tracks::CreateMidi(-1))
        ));
        assert!(matches!(
            parse(&words("create audio --index=3")),
            Some(Tracks::CreateAudio(3))
        ));
        assert!(matches!(
            parse(&words("create midi --index -5")),
            Some(Tracks::CreateMidi(-5))
        ));
        assert!(matches!(parse(&words("delete 2")), Some(Tracks::Delete(2))));
        for line in [
            "",
            "list now",
            "create",
            "create midi 3",
            "create midi --index",
            "create midi --index x",
            "create midi --index +1",
            "delete",
            "delete -1",
            "delete 1 2",
            "delete x",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
