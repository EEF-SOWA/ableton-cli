//! Answers the `_ABLETON_CLI_COMPLETE` calls of the installed completion scripts, as Typer does.

use std::process::ExitCode;

use crate::cli_surface::{Node, Param, completion_script, find_option, surface};
use crate::platform_paths::env_text;

const COMPLETE_VAR: &str = "_ABLETON_CLI_COMPLETE";

type Item = (String, Option<String>);

/// Handles a completion call; `None` when the variable is unset and this is a normal run.
pub fn run_from_env() -> Option<ExitCode> {
    let instruction = env_text(COMPLETE_VAR)?;
    let Some((action, shell)) = instruction.split_once('_') else {
        eprintln!("Invalid completion instruction.");
        return Some(ExitCode::from(1));
    };
    let Some(script) = completion_script(shell) else {
        eprintln!("Shell {shell} not supported.");
        return Some(ExitCode::from(1));
    };
    match action {
        "source" => crate::output::outln!("{script}"),
        "complete" => {
            let (args, incomplete) = completion_args(shell, env_text);
            let items = complete(&args, &incomplete);
            if shell == "fish" {
                match env_text("_TYPER_COMPLETE_FISH_ACTION").as_deref() {
                    Some("get-args") => {}
                    // The exit code tells fish whether to offer arguments or files.
                    Some("is-args") => return Some(ExitCode::from(u8::from(items.is_empty()))),
                    _ => return Some(ExitCode::SUCCESS),
                }
            }
            crate::output::outln!("{}", format_items(shell, &items));
        }
        _ => {
            eprintln!("Completion instruction \"{action}\" not supported.");
            return Some(ExitCode::from(1));
        }
    }
    Some(ExitCode::SUCCESS)
}

/// The finished words after the program name, and the word being completed.
fn completion_args(shell: &str, var: impl Fn(&str) -> Option<String>) -> (Vec<String>, String) {
    if shell == "bash" {
        let mut words = split_words(&var("COMP_WORDS").unwrap_or_default());
        let current = var("COMP_CWORD")
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(words.len());
        let incomplete = words.get(current).cloned().unwrap_or_default();
        words.truncate(current);
        // bash splits `--output=j` into three words.
        let incomplete = if incomplete == "=" {
            String::new()
        } else {
            incomplete
        };
        return (
            words.into_iter().skip(1).filter(|w| w != "=").collect(),
            incomplete,
        );
    }
    let line = var("_TYPER_COMPLETE_ARGS").unwrap_or_default();
    let mut args: Vec<String> = split_words(&line).into_iter().skip(1).collect();
    if matches!(shell, "powershell" | "pwsh") {
        let incomplete = var("_TYPER_COMPLETE_WORD_TO_COMPLETE").unwrap_or_default();
        if !incomplete.is_empty() {
            args.pop();
        }
        return (args, incomplete);
    }
    let incomplete = if line.ends_with(' ') {
        String::new()
    } else {
        args.pop().unwrap_or_default()
    };
    (args, incomplete)
}

/// Splits like a POSIX shell, keeping an unfinished quote or escape as a partial word.
fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (None, c) if c.is_whitespace() => words.extend(word.take()),
            (None, '"' | '\'') => {
                quote = Some(ch);
                word.get_or_insert_default();
            }
            (Some(open), c) if c == open => quote = None,
            (None | Some('"'), '\\') => word.get_or_insert_default().extend(chars.next()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

fn complete(args: &[String], incomplete: &str) -> Vec<Item> {
    let surf = surface();
    let mut node = &surf.root;
    let mut used: Vec<&str> = Vec::new();
    let mut pending: Option<&Param> = None;
    let mut positionals = 0;
    let mut only_positionals = false;
    for arg in args {
        if pending.take().is_some() {
            continue;
        }
        if arg == "--" {
            only_positionals = true;
        } else if arg.starts_with('-') && arg.len() > 1 && !only_positionals {
            let (name, inline) = match arg.split_once('=') {
                Some((name, _)) => (name, true),
                None => (arg.as_str(), false),
            };
            if let Some(param) = find_option(node, name) {
                used.push(&param.name);
                pending = (!param.is_flag && !inline).then_some(param);
            }
        } else if node.kind == "group" {
            let mut path = node.path.clone();
            path.push(arg.clone());
            let Some(child) = surf.commands.get(&path.join(" ")) else {
                break;
            };
            node = child;
            used.clear();
        } else {
            positionals += 1;
        }
    }

    if let Some(param) = pending {
        return choices(param, incomplete);
    }
    if !only_positionals && incomplete.starts_with('-') {
        if let Some((name, value)) = incomplete.split_once('=') {
            return find_option(node, name).map_or_else(Vec::new, |param| choices(param, value));
        }
        return options(node, &used, incomplete);
    }
    if node.kind == "group" {
        return node
            .subcommands
            .iter()
            .filter(|name| name.starts_with(incomplete))
            .map(|name| {
                let mut path = node.path.clone();
                path.push(name.clone());
                let help = surf
                    .commands
                    .get(&path.join(" "))
                    .map(|c| short_help(&c.help));
                (name.clone(), help.filter(|text| !text.is_empty()))
            })
            .collect();
    }
    node.params
        .iter()
        .filter(|param| param.kind == "argument")
        .nth(positionals)
        .map_or_else(Vec::new, |param| choices(param, incomplete))
}

fn choices(param: &Param, incomplete: &str) -> Vec<Item> {
    let matching = param.choices.iter().filter(|c| c.starts_with(incomplete));
    matching.map(|choice| (choice.clone(), None)).collect()
}

fn options(node: &Node, used: &[&str], incomplete: &str) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for param in &node.params {
        let taken = !param.multiple && used.contains(&param.name.as_str());
        if param.kind != "option" || taken {
            continue;
        }
        let help = Some(param.help.clone()).filter(|text| !text.is_empty());
        for name in param.opts.iter().chain(&param.secondary_opts) {
            items.push((name.clone(), help.clone()));
        }
    }
    items.push((
        "--help".to_string(),
        Some("Show this message and exit.".to_string()),
    ));
    items.retain(|(name, _)| name.starts_with(incomplete));
    items
}

/// Click's `make_default_short_help`: the first sentence, cut to 45 characters.
fn short_help(help: &str) -> String {
    const MAX: usize = 45;
    let paragraph = help.split("\n\n").next().unwrap_or("");
    let words: Vec<&str> = paragraph.split_whitespace().collect();
    let first_sentence = words.iter().position(|word| word.ends_with('.'));
    let sentence = words[..first_sentence.map_or(words.len(), |i| i + 1)].join(" ");
    if sentence.chars().count() <= MAX {
        return sentence;
    }
    let mut short = String::new();
    for word in &words {
        let gap = usize::from(!short.is_empty());
        if short.chars().count() + gap + word.chars().count() + "...".len() > MAX {
            break;
        }
        if gap == 1 {
            short.push(' ');
        }
        short.push_str(word);
    }
    short + "..."
}

fn format_items(shell: &str, items: &[Item]) -> String {
    let join = |format: &dyn Fn(&str, Option<&str>) -> String| {
        let lines: Vec<String> = items
            .iter()
            .map(|(value, help)| format(value, help.as_deref()))
            .collect();
        lines.join("\n")
    };
    match shell {
        // zsh evaluates this output, so no match must still be a valid command.
        "zsh" if items.is_empty() => "_files".to_string(),
        "zsh" => {
            let escape = |text: &str| {
                text.replace('"', "\"\"")
                    .replace('\'', "''")
                    .replace('$', "\\$")
                    .replace('`', "\\`")
                    .replace(':', "\\\\:")
            };
            let list = join(&|value, help| match help {
                Some(help) => format!("\"{}\":\"{}\"", escape(value), escape(help)),
                None => format!("\"{}\"", escape(value)),
            });
            format!("_arguments '*: :(({list}))'")
        }
        "fish" => join(&|value, help| match help {
            Some(help) => format!("{value}\t{}", help.replace(char::is_whitespace, " ")),
            None => value.to_string(),
        }),
        "powershell" | "pwsh" => join(&|value, help| format!("{value}:::{}", help.unwrap_or(" "))),
        _ => join(&|value, _| value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(shell: &str, line: &str) -> String {
        let (args, incomplete) = completion_args(shell, |name| match name {
            "_TYPER_COMPLETE_ARGS" | "COMP_WORDS" => Some(line.to_string()),
            "COMP_CWORD" => Some((line.split(' ').count() - 1).to_string()),
            _ => None,
        });
        format_items(shell, &complete(&args, &incomplete))
    }

    #[test]
    fn completions_match_typer() {
        for (shell, line, expected) in [
            (
                "zsh",
                "ableton-cli sc",
                "_arguments '*: :((\"screenshot\"\n\"scenes\":\"Scenes commands\"))'",
            ),
            (
                "zsh",
                "ableton-cli live-menu g",
                "_arguments '*: :((\"group\":\"Group a contiguous track range (Edit >...\"))'",
            ),
            (
                "zsh",
                "ableton-cli --output json scenes create --i",
                "_arguments '*: :((\"--index\":\"Insert index (-1 for append)\"))'",
            ),
            ("zsh", "ableton-cli scenes name set 0 ", "_files"),
            ("bash", "ableton-cli --output ", "human\njson"),
            ("bash", "ableton-cli --output=j", "json"),
            ("bash", "ableton-cli --output =", "human\njson"),
            ("bash", "ableton-cli --output = j", "json"),
            ("bash", "ableton-cli --output json --output", ""),
            ("bash", "ableton-cli scenes create --index ", ""),
            ("bash", "ableton-cli sc", "screenshot\nscenes"),
            (
                "fish",
                "ableton-cli sc",
                "screenshot\nscenes\tScenes commands",
            ),
        ] {
            assert_eq!(at(shell, line), expected, "{shell} {line:?}");
        }
    }

    #[test]
    fn words_split_like_a_shell() {
        assert_eq!(
            split_words(r#"a "b c" d\ e 'f"g' "h i"#),
            ["a", "b c", "d e", "f\"g", "h i"]
        );
    }
}
