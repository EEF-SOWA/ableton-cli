//! The `scenes` command group, as in `commands/scenes.py`.

use std::process::ExitCode;

use serde_json::{Value, json};

use crate::remote::{
    call, executed, parse_int_arg, parse_text_arg, require_non_empty_string, require_non_negative,
};
use crate::runtime::{Runtime, execute_command};

const SCENE_INDEX_HINT: &str = "Use a valid scene index from 'scenes list'.";
const SCENE_SOURCE_HINT: &str = "Use a valid source scene index from 'scenes list'.";
const SCENE_DESTINATION_HINT: &str = "Use a valid destination scene index from 'scenes list'.";
const SCENE_NAME_HINT: &str = "Pass a non-empty scene name.";
const SCENE_INSERT_INDEX_HINT: &str = "Use -1 for append or a non-negative insertion index.";

pub enum Scenes {
    List,
    Create { index: i64 },
    NameSet { scene: i64, name: String },
    Fire(i64),
    Delete(i64),
    Move { from: i64, to: i64 },
}

fn scene_index(text: &str) -> Option<i64> {
    parse_int_arg(text, false)
}

pub fn parse(args: &[String]) -> Option<Scenes> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["list"] => Some(Scenes::List),
        ["create"] => Some(Scenes::Create { index: -1 }),
        ["create", "--index", value] => {
            parse_int_arg(value, true).map(|index| Scenes::Create { index })
        }
        ["create", option] => option
            .strip_prefix("--index=")
            .and_then(|value| parse_int_arg(value, true))
            .map(|index| Scenes::Create { index }),
        ["name", "set", scene, name] => Some(Scenes::NameSet {
            scene: scene_index(scene)?,
            name: parse_text_arg(name)?,
        }),
        ["fire", scene] => scene_index(scene).map(Scenes::Fire),
        ["delete", scene] => scene_index(scene).map(Scenes::Delete),
        ["move", from, to] => Some(Scenes::Move {
            from: scene_index(from)?,
            to: scene_index(to)?,
        }),
        _ => None,
    }
}

impl Scenes {
    fn name(&self) -> &'static str {
        match self {
            Self::List => "scenes list",
            Self::Create { .. } => "scenes create",
            Self::NameSet { .. } => "scenes name set",
            Self::Fire(_) => "scenes fire",
            Self::Delete(_) => "scenes delete",
            Self::Move { .. } => "scenes move",
        }
    }

    fn args(&self) -> Value {
        match self {
            Self::List => json!({}),
            Self::Create { index } => json!({ "index": index }),
            Self::NameSet { scene, name } => json!({ "scene": scene, "name": name }),
            Self::Fire(scene) | Self::Delete(scene) => json!({ "scene": scene }),
            Self::Move { from, to } => json!({ "from": from, "to": to }),
        }
    }
}

pub fn execute(command: &Scenes, runtime: &Runtime) -> Option<ExitCode> {
    execute_command(runtime, command.name(), command.args(), || {
        // Validation runs before the client is built, as in the original.
        let (remote, args) = match command {
            Scenes::List => ("scenes_list", json!({})),
            Scenes::Create { index } => {
                if *index < -1 {
                    return Err(crate::errors::AppError::invalid_argument(
                        format!("index must be >= -1, got {index}"),
                        SCENE_INSERT_INDEX_HINT,
                    )
                    .into());
                }
                ("create_scene", json!({ "index": index }))
            }
            Scenes::NameSet { scene, name } => {
                let scene = require_non_negative("scene", *scene, SCENE_INDEX_HINT)?;
                let name = require_non_empty_string("name", name, SCENE_NAME_HINT)?;
                ("set_scene_name", json!({ "scene": scene, "name": name }))
            }
            Scenes::Fire(scene) => {
                let scene = require_non_negative("scene", *scene, SCENE_INDEX_HINT)?;
                ("fire_scene", json!({ "scene": scene }))
            }
            Scenes::Delete(scene) => {
                let scene = require_non_negative("scene", *scene, SCENE_INDEX_HINT)?;
                ("scenes_delete", json!({ "scene": scene }))
            }
            Scenes::Move { from, to } => {
                let from = require_non_negative("from", *from, SCENE_SOURCE_HINT)?;
                let to = require_non_negative("to", *to, SCENE_DESTINATION_HINT)?;
                ("scenes_move", json!({ "from": from, "to": to }))
            }
        };
        let mut client = runtime.client()?;
        executed(call(&mut client, remote, args)?)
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
        assert!(matches!(parse(&words("list")), Some(Scenes::List)));
        assert!(matches!(
            parse(&words("create")),
            Some(Scenes::Create { index: -1 })
        ));
        assert!(matches!(
            parse(&words("create --index -1")),
            Some(Scenes::Create { index: -1 })
        ));
        assert!(matches!(
            parse(&words("create --index=3")),
            Some(Scenes::Create { index: 3 })
        ));
        assert!(matches!(
            parse(&words("move 1 2")),
            Some(Scenes::Move { from: 1, to: 2 })
        ));
        for line in [
            "",
            "fire",
            "fire -1",
            "fire +1",
            "fire 1_0",
            "fire x",
            "create --index",
            "create --index x",
            "create --index=+1",
            "create 3",
            "name set 1",
            "name set 1 -x",
            "move 1",
            "list now",
        ] {
            assert!(parse(&words(line)).is_none(), "{line}");
        }
    }
}
