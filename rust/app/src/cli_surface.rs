//! Native `--help`, `--install-completion`/`--show-completion`, and Click/Rich usage error
//! formatting driven by `tests/snapshots/command_surface_snapshot.json`.

use std::collections::{BTreeMap, HashMap};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode};
use std::sync::OnceLock;

use serde_json::Value;

use crate::pystr::{self, IntParse};
use crate::remote::parse_signed_float_arg;

const COMMAND_SURFACE_SNAPSHOT: &str =
    include_str!("../../../tests/snapshots/command_surface_snapshot.json");

const BOX_INNER_WIDTH: usize = 76;

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub kind: String,
    pub metavar: Option<String>,
    pub opts: Vec<String>,
    pub secondary_opts: Vec<String>,
    pub is_flag: bool,
    pub required: bool,
    pub nargs: i64,
    pub multiple: bool,
    pub type_class: String,
    pub choices: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub help: String,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: String,
    pub path: Vec<String>,
    pub help: String,
    pub help_text: Vec<String>,
    pub no_args_is_help: bool,
    pub subcommands: Vec<String>,
    pub params: Vec<Param>,
}

pub struct CliSurface {
    pub root: Node,
    pub commands: BTreeMap<String, Node>,
}

static SURFACE: OnceLock<CliSurface> = OnceLock::new();

pub fn surface() -> &'static CliSurface {
    SURFACE.get_or_init(load_surface)
}

fn string_vec(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn help_field(val: &Value) -> String {
    let help = val.get("help").and_then(Value::as_str);
    help.unwrap_or("").to_string()
}

fn parse_param(val: &Value) -> Param {
    let type_obj = val.get("type");
    let type_class = type_obj
        .and_then(|t| t.get("class"))
        .and_then(Value::as_str)
        .unwrap_or("StringParamType")
        .to_string();
    let choices = string_vec(type_obj.and_then(|t| t.get("choices")));
    let min = type_obj.and_then(|t| t.get("min")).and_then(Value::as_f64);
    let max = type_obj.and_then(|t| t.get("max")).and_then(Value::as_f64);
    Param {
        name: val
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        kind: val
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("option")
            .to_string(),
        metavar: val
            .get("metavar")
            .and_then(Value::as_str)
            .map(str::to_string),
        opts: string_vec(val.get("opts")),
        secondary_opts: string_vec(val.get("secondary_opts")),
        is_flag: val.get("is_flag").and_then(Value::as_bool).unwrap_or(false),
        required: val
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        nargs: val.get("nargs").and_then(Value::as_i64).unwrap_or(1),
        multiple: val
            .get("multiple")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        type_class,
        choices,
        min,
        max,
        help: help_field(val),
    }
}

fn parse_node(val: &Value) -> Node {
    let params = val
        .get("params")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(parse_param).collect())
        .unwrap_or_default();
    Node {
        kind: val
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("command")
            .to_string(),
        path: string_vec(val.get("path")),
        help: help_field(val),
        help_text: string_vec(val.get("help_text")),
        no_args_is_help: val
            .get("no_args_is_help")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        subcommands: string_vec(val.get("subcommands")),
        params,
    }
}

fn load_surface() -> CliSurface {
    let parsed: Value = serde_json::from_str(COMMAND_SURFACE_SNAPSHOT)
        .expect("command_surface_snapshot.json is valid JSON");
    let root = parse_node(parsed.get("root").expect("snapshot has root"));
    let mut commands = BTreeMap::new();
    if let Some(obj) = parsed.get("commands").and_then(Value::as_object) {
        for (key, val) in obj {
            commands.insert(key.clone(), parse_node(val));
        }
    }
    CliSurface { root, commands }
}

fn rewrite_usage_line(line: &str, path: &[String]) -> String {
    if path.is_empty() {
        return line.to_string();
    }
    let leaf = path.last().map(String::as_str).unwrap_or("");
    let prefix = format!(" Usage: {leaf}");
    if let Some(rest) = line.strip_prefix(&prefix) {
        let full = format!(" Usage: ableton-cli {}{rest}", path.join(" "));
        // Pad or trim to 80 chars only if it fits cleanly; Typer outputs 80-col padded lines.
        if full.len() < 80 {
            format!("{full:<80}")
        } else {
            full
        }
    } else {
        line.to_string()
    }
}

pub fn print_help(node: &Node) {
    for line in &node.help_text {
        crate::output::outln!("{}", rewrite_usage_line(line, &node.path));
    }
}

pub fn usage_line(node: &Node) -> String {
    if node.path.is_empty() {
        return "Usage: ableton-cli [OPTIONS] COMMAND [ARGS]...".to_string();
    }
    for line in &node.help_text {
        let trimmed = line.trim();
        if trimmed.starts_with("Usage: ") {
            let leaf = node.path.last().map(String::as_str).unwrap_or("");
            let prefix = format!("Usage: {leaf}");
            if let Some(rest) = trimmed.strip_prefix(&prefix) {
                return format!("Usage: ableton-cli {}{rest}", node.path.join(" "));
            }
            return trimmed.to_string();
        }
    }
    format!("Usage: ableton-cli {} [OPTIONS]", node.path.join(" "))
}

pub fn try_help_line(node: &Node) -> String {
    if node.path.is_empty() {
        "Try 'ableton-cli --help' for help.".to_string()
    } else {
        format!("Try 'ableton-cli {} --help' for help.", node.path.join(" "))
    }
}

/// Display width of a single Unicode scalar matching `rich.cells.cell_len`.
pub fn rich_cell_width(ch: char) -> usize {
    let cp = ch as u32;
    if ch.is_control()
        || matches!(
            cp,
            0x0300..=0x036F
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x200B..=0x200D
                | 0x20D0..=0x20FF
                | 0xFE00..=0xFE0F
                | 0xFE20..=0xFE2F
                | 0xFEFF
                | 0x1F3FB..=0x1F3FF
                | 0xE0100..=0xE01EF
        )
    {
        return 0;
    }
    if matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F900..=0x1F9FF
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    ) {
        return 2;
    }
    1
}

fn cell_len(text: &str) -> usize {
    text.chars().map(rich_cell_width).sum()
}

fn wrap_rich_lines(message: &str, max_width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in message.split('\n') {
        let mut current = String::new();
        let mut current_w = 0usize;
        for word in raw_line.split_whitespace() {
            let word_w = cell_len(word);
            if current.is_empty() {
                if word_w <= max_width {
                    current.push_str(word);
                    current_w = word_w;
                } else {
                    for ch in word.chars() {
                        let cw = rich_cell_width(ch);
                        if current_w + cw > max_width && !current.is_empty() {
                            out.push(current);
                            current = String::new();
                            current_w = 0;
                        }
                        current.push(ch);
                        current_w += cw;
                    }
                }
            } else if current_w + 1 + word_w <= max_width {
                current.push(' ');
                current.push_str(word);
                current_w += 1 + word_w;
            } else {
                out.push(current);
                current = word.to_string();
                current_w = word_w;
            }
        }
        out.push(current);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

pub fn emit_rich_error(node: &Node, message: &str) -> ExitCode {
    // Click's parser raises a missing option value without a context, so no usage is shown.
    if !(message.starts_with("Option '") && message.ends_with("' requires an argument.")) {
        eprintln!("{}", usage_line(node));
        eprintln!("{}", try_help_line(node));
    }
    eprintln!("╭─ Error ──────────────────────────────────────────────────────────────────────╮");
    for line in wrap_rich_lines(message, BOX_INNER_WIDTH) {
        let pad = BOX_INNER_WIDTH.saturating_sub(cell_len(&line));
        eprintln!("│ {line}{} │", " ".repeat(pad));
    }
    eprintln!("╰──────────────────────────────────────────────────────────────────────────────╯");
    ExitCode::from(2)
}

/// Python `difflib.SequenceMatcher(None, a, b).ratio()`.
fn sequence_ratio(a: &str, b: &str) -> f64 {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let total = ac.len() + bc.len();
    if total == 0 {
        return 1.0;
    }
    let matches = lcs_len_blocks(&ac, &bc);
    (2.0 * matches as f64) / (total as f64)
}

fn lcs_len_blocks(a: &[char], b: &[char]) -> usize {
    // Standard DP LCS matches Python's SequenceMatcher matching-block sum for short command names.
    let mut prev = vec![0usize; b.len() + 1];
    let mut curr = vec![0usize; b.len() + 1];
    for &ca in a {
        for (j, &cb) in b.iter().enumerate() {
            curr[j + 1] = if ca == cb {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn get_close_matches(word: &str, possibilities: &[String], n: usize, cutoff: f64) -> Vec<String> {
    let mut scored: Vec<(f64, &str)> = possibilities
        .iter()
        .filter_map(|p| {
            let r = sequence_ratio(word, p);
            (r >= cutoff).then_some((r, p.as_str()))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored
        .into_iter()
        .take(n)
        .map(|(_, s)| s.to_string())
        .collect()
}

fn validate_param_value(param: &Param, opt_label: &str, raw: &str) -> Result<(), String> {
    match param.type_class.as_str() {
        "TyperChoice" => {
            if !param.choices.iter().any(|c| c == raw) {
                let choices = param
                    .choices
                    .iter()
                    .map(|c| format!("'{c}'"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "Invalid value for '{opt_label}': '{raw}' is not one of {choices}."
                ));
            }
        }
        "IntParamType" | "IntRange" => {
            let IntParse::Value(num) = pystr::parse_int(raw) else {
                return Err(format!(
                    "Invalid value for '{opt_label}': '{raw}' is not a valid integer."
                ));
            };
            if let Some(min) = param.min
                && (num as f64) < min
            {
                return Err(format!(
                    "Invalid value for '{opt_label}': {num} is not in the range x>={}.",
                    min as i64
                ));
            }
            if let Some(max) = param.max
                && (num as f64) > max
            {
                return Err(format!(
                    "Invalid value for '{opt_label}': {num} is not in the range x<={}.",
                    max as i64
                ));
            }
        }
        "FloatParamType" | "FloatRange" => {
            let Some(num) = parse_signed_float_arg(raw) else {
                return Err(format!(
                    "Invalid value for '{opt_label}': '{raw}' is not a valid float."
                ));
            };
            if let Some(min) = param.min
                && num < min
            {
                return Err(format!(
                    "Invalid value for '{opt_label}': {num} is not in the range x>={min}."
                ));
            }
            if let Some(max) = param.max
                && num > max
            {
                return Err(format!(
                    "Invalid value for '{opt_label}': {num} is not in the range x<={max}."
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn find_option<'a>(node: &'a Node, opt_name: &str) -> Option<&'a Param> {
    node.params.iter().find(|p| {
        p.kind == "option"
            && (p.opts.iter().any(|o| o == opt_name)
                || p.secondary_opts.iter().any(|o| o == opt_name))
    })
}

fn param_metavar(param: &Param) -> String {
    if let Some(m) = &param.metavar {
        return m.clone();
    }
    param.name.to_ascii_uppercase()
}

/// The option that `token` names in the command that `name` and `args` lead to.
pub fn command_option(name: &str, args: &[String], token: &str) -> Option<&'static Param> {
    let commands = &surface().commands;
    let mut path = name.to_string();
    let mut leaf = commands.get(&path);
    for arg in args {
        path = format!("{path} {arg}");
        match commands.get(&path) {
            Some(child) => leaf = Some(child),
            None => break,
        }
    }
    let option = token.split_once('=').map_or(token, |(option, _)| option);
    find_option(leaf?, option)
}

pub fn handle_command(args: &[String]) -> ExitCode {
    let surf = surface();
    let mut node: &Node = &surf.root;
    let mut idx = 0usize;

    while idx < args.len() && node.kind == "group" {
        let tok = &args[idx];
        if tok == "--help" {
            print_help(node);
            return ExitCode::SUCCESS;
        }
        if tok == "--" {
            idx += 1;
            continue;
        }
        if tok.starts_with('-') && tok != "-" {
            let opt_name = tok.split_once('=').map(|(n, _)| n).unwrap_or(tok.as_str());
            if let Some(param) = find_option(node, opt_name) {
                idx += 1;
                if !param.is_flag {
                    let val = if let Some((_, v)) = tok.split_once('=') {
                        v
                    } else if let Some(next) = args.get(idx) {
                        idx += 1;
                        next.as_str()
                    } else {
                        return emit_rich_error(
                            node,
                            &format!("Option '{opt_name}' requires an argument."),
                        );
                    };
                    if let Err(msg) = validate_param_value(param, opt_name, val) {
                        return emit_rich_error(node, &msg);
                    }
                }
                continue;
            }
            return emit_rich_error(node, &format!("No such option: {opt_name}"));
        }

        let mut next_path = node.path.clone();
        next_path.push(tok.clone());
        let key = next_path.join(" ");
        if let Some(child) = surf.commands.get(&key) {
            node = child;
            idx += 1;
        } else {
            let matches = get_close_matches(tok, &node.subcommands, 3, 0.6);
            let msg = match matches.as_slice() {
                [] => format!("No such command '{tok}'."),
                [one] => format!("No such command '{tok}'. Did you mean '{one}'?"),
                many => {
                    let quoted = many
                        .iter()
                        .map(|m| format!("'{m}'"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("No such command '{tok}'.\n\nDid you mean one of these?\n    {quoted}")
                }
            };
            return emit_rich_error(node, &msg);
        }
    }

    let rest = &args[idx..];
    if node.kind == "group" {
        if node.no_args_is_help {
            print_help(node);
            return ExitCode::from(2);
        }
        return emit_rich_error(node, "Missing command.");
    }

    // Leaf command: scan options and positionals in Click order.
    let mut seen_opts: Vec<String> = Vec::new();
    let mut positionals: Vec<&str> = Vec::new();
    let mut after_double_dash = false;
    let mut i = 0usize;

    while i < rest.len() {
        let tok = &rest[i];
        if !after_double_dash && tok == "--" {
            after_double_dash = true;
            i += 1;
            continue;
        }
        if !after_double_dash && tok == "--help" {
            print_help(node);
            return ExitCode::SUCCESS;
        }
        if !after_double_dash && tok.starts_with('-') && tok != "-" {
            let (opt_name, inline) = match tok.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n, Some(v)),
                _ => (tok.as_str(), None),
            };
            let Some(param) = find_option(node, opt_name) else {
                return emit_rich_error(node, &format!("No such option: {opt_name}"));
            };
            seen_opts.push(param.name.clone());
            i += 1;
            if !param.is_flag {
                let val = if let Some(v) = inline {
                    v
                } else if let Some(next) = rest.get(i) {
                    i += 1;
                    next.as_str()
                } else {
                    return emit_rich_error(
                        node,
                        &format!("Option '{opt_name}' requires an argument."),
                    );
                };
                if let Err(msg) = validate_param_value(param, opt_name, val) {
                    return emit_rich_error(node, &msg);
                }
            }
            continue;
        }
        positionals.push(tok.as_str());
        i += 1;
    }

    let arg_params: Vec<&Param> = node
        .params
        .iter()
        .filter(|p| p.kind == "argument")
        .collect();
    let variadic = arg_params.iter().any(|p| p.nargs < 0 || p.multiple);
    let max_pos: usize = arg_params
        .iter()
        .map(|p| usize::try_from(p.nargs.max(0)).unwrap_or(0))
        .sum();
    if !variadic && positionals.len() > max_pos {
        let extra = &positionals[max_pos..];
        let joined = extra.join(" ");
        let msg = if extra.len() == 1 {
            format!("Got unexpected extra argument ({joined})")
        } else {
            format!("Got unexpected extra arguments ({joined})")
        };
        return emit_rich_error(node, &msg);
    }

    for param in &node.params {
        if param.kind == "option" && param.required && !seen_opts.iter().any(|s| s == &param.name) {
            let opt = param.opts.first().map(String::as_str).unwrap_or("");
            return emit_rich_error(node, &format!("Missing option '{opt}'."));
        }
    }

    let mut pos_idx = 0usize;
    for param in &arg_params {
        let count = usize::try_from(param.nargs.max(0)).unwrap_or(0);
        if param.nargs < 0 {
            if param.required && pos_idx >= positionals.len() {
                return emit_rich_error(
                    node,
                    &format!("Missing argument '{}'.", param_metavar(param)),
                );
            }
            for val in &positionals[pos_idx..] {
                if let Err(msg) = validate_param_value(param, &param_metavar(param), val) {
                    return emit_rich_error(node, &msg);
                }
            }
            pos_idx = positionals.len();
            continue;
        }
        if pos_idx + count > positionals.len() {
            if param.required {
                return emit_rich_error(
                    node,
                    &format!("Missing argument '{}'.", param_metavar(param)),
                );
            }
            break;
        }
        for val in &positionals[pos_idx..pos_idx + count] {
            if let Err(msg) = validate_param_value(param, &param_metavar(param), val) {
                return emit_rich_error(node, &msg);
            }
        }
        pos_idx += count;
    }

    // Fallback safety: if a valid command wasn't matched by `commands::parse`, report usage error.
    emit_rich_error(node, "Invalid command arguments.")
}

fn detect_shell() -> Option<String> {
    if env::var("_TYPER_COMPLETE_TEST_DISABLE_SHELL_DETECTION").is_ok_and(|v| !v.is_empty()) {
        return None;
    }
    let output = ProcessCommand::new("ps")
        .args(["-ww", "-o", "pid=", "-o", "ppid=", "-o", "args="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut table: HashMap<u32, (u32, String)> = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let mut parts = trimmed.split_whitespace();
        let Some(pid_s) = parts.next() else {
            continue;
        };
        let Some(ppid_s) = parts.next() else {
            continue;
        };
        let Ok(pid) = pid_s.parse::<u32>() else {
            continue;
        };
        let Ok(ppid) = ppid_s.parse::<u32>() else {
            continue;
        };
        let cmd = parts.next().unwrap_or("");
        let base = cmd
            .rsplit('/')
            .next()
            .unwrap_or(cmd)
            .trim_start_matches('-')
            .to_ascii_lowercase();
        table.insert(pid, (ppid, base));
    }

    let mut cur = std::process::id();
    for _ in 0..10 {
        let Some((ppid, name)) = table.get(&cur) else {
            break;
        };
        if matches!(
            name.as_str(),
            "bash" | "zsh" | "fish" | "pwsh" | "powershell"
        ) {
            return Some(name.clone());
        }
        if *ppid == 0 || *ppid == cur {
            break;
        }
        cur = *ppid;
    }
    None
}

/// Typer's `Shells` choices, in declaration order.
pub const COMPLETION_SHELLS: [&str; 5] = ["bash", "zsh", "fish", "powershell", "pwsh"];

pub fn completion_script(shell: &str) -> Option<String> {
    let prog = "ableton-cli";
    let var = "_ABLETON_CLI_COMPLETE";
    let func = "_ableton_cli_completion";
    let body = match shell {
        "bash" => format!(
            "{func}() {{\n    local IFS=$'\n'\n    COMPREPLY=( $( env COMP_WORDS=\"${{COMP_WORDS[*]}}\" \\\n                   COMP_CWORD=$COMP_CWORD \\\n                   {var}=complete_bash $1 ) )\n    return 0\n}}\n\ncomplete -o default -F {func} {prog}"
        ),
        "zsh" => format!(
            "#compdef {prog}\n\n{func}() {{\n  eval $(env _TYPER_COMPLETE_ARGS=\"${{words[1,$CURRENT]}}\" {var}=complete_zsh {prog})\n}}\n\ncompdef {func} {prog}"
        ),
        "fish" => format!(
            "complete --command {prog} --no-files --arguments \"(env {var}=complete_fish _TYPER_COMPLETE_FISH_ACTION=get-args _TYPER_COMPLETE_ARGS=(commandline -cp) {prog})\" --condition \"env {var}=complete_fish _TYPER_COMPLETE_FISH_ACTION=is-args _TYPER_COMPLETE_ARGS=(commandline -cp) {prog}\""
        ),
        "powershell" | "pwsh" => format!(
            "Import-Module PSReadLine\nSet-PSReadLineKeyHandler -Chord Tab -Function MenuComplete\n$scriptblock = {{\n    param($wordToComplete, $commandAst, $cursorPosition)\n    $Env:{var} = \"complete_powershell\"\n    $Env:_TYPER_COMPLETE_ARGS = $commandAst.ToString()\n    $Env:_TYPER_COMPLETE_WORD_TO_COMPLETE = $wordToComplete\n    {prog} | ForEach-Object {{\n        $commandArray = $_ -Split \":::\"\n        $command = $commandArray[0]\n        $helpString = $commandArray[1]\n        [System.Management.Automation.CompletionResult]::new(\n            $command, $command, 'ParameterValue', $helpString)\n    }}\n    $Env:{var} = \"\"\n    $Env:_TYPER_COMPLETE_ARGS = \"\"\n    $Env:_TYPER_COMPLETE_WORD_TO_COMPLETE = \"\"\n}}\nRegister-ArgumentCompleter -Native -CommandName {prog} -ScriptBlock $scriptblock"
        ),
        _ => return None,
    };
    Some(body)
}

fn home_dir() -> Option<PathBuf> {
    env::var_os("HOME").map(PathBuf::from)
}

/// An rc file's text, empty when missing; an unreadable one is an error, so it is never
/// overwritten (Typer fails before writing).
fn read_rc(path: &Path) -> Result<String, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(format!("Could not read {}: {err}", path.display())),
    }
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let parent = path.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(parent)
        .and_then(|()| fs::write(path, text))
        .map_err(|err| format!("Could not write {}: {err}", path.display()))
}

/// Writes the rc file and script as `install_bash`/`install_zsh`/`install_fish` in Typer do.
/// `None` is a shell with no installer here.
fn install_script(shell: &str, home: &Path, script: &str) -> Result<Option<PathBuf>, String> {
    let dest = match shell {
        "bash" => {
            let dest = home.join(".bash_completions").join("ableton-cli.sh");
            let rc_path = home.join(".bashrc");
            let mut rc = read_rc(&rc_path)?;
            let line = format!("source '{}'", dest.display());
            if !rc.contains(&line) {
                rc.push_str(&format!("\n{line}"));
            }
            rc.push('\n');
            // The script comes first, so a failure never leaves the rc file sourcing a missing one.
            write_file(&dest, script)?;
            write_file(&rc_path, &rc)?;
            dest
        }
        "zsh" => {
            let rc_path = home.join(".zshrc");
            let mut rc = read_rc(&rc_path)?;
            let line = "fpath+=~/.zfunc; autoload -Uz compinit; compinit";
            if !rc.contains(line) {
                rc.push_str(&format!("\n{line}\n"));
            }
            if !rc.contains("zstyle") {
                rc.push_str("\nzstyle ':completion:*' menu select\n");
            }
            write_file(&rc_path, &format!("{}\n", pystr::strip(&rc)))?;
            let dest = home.join(".zfunc").join("_ableton-cli");
            write_file(&dest, script)?;
            dest
        }
        "fish" => {
            let dest = home.join(".config/fish/completions/ableton-cli.fish");
            write_file(&dest, &format!("{script}\n"))?;
            dest
        }
        _ => return Ok(None),
    };
    Ok(Some(dest))
}

pub fn handle_completion(install: bool, show: bool, explicit_shell: Option<&str>) -> ExitCode {
    let detected = explicit_shell.map(str::to_string).or_else(detect_shell);
    if show {
        let shell = detected.as_deref().unwrap_or("");
        let Some(script) = completion_script(shell) else {
            eprintln!("Shell {shell} not supported.");
            return ExitCode::from(1);
        };
        crate::output::outln!("{script}");
        return ExitCode::SUCCESS;
    }
    if install {
        let Some(shell) = detected.as_deref() else {
            crate::output::outln!("Shell None is not supported.");
            return ExitCode::from(1);
        };
        let Some(script) = completion_script(shell) else {
            crate::output::outln!("Shell {shell} is not supported.");
            return ExitCode::from(1);
        };
        let Some(home) = home_dir() else {
            crate::output::outln!("Shell {shell} is not supported.");
            return ExitCode::from(1);
        };
        let dest = match install_script(shell, &home, &script) {
            Ok(Some(dest)) => dest,
            Ok(None) => {
                crate::output::outln!("Shell {shell} is not supported.");
                return ExitCode::from(1);
            }
            Err(message) => {
                eprintln!("{message}");
                return ExitCode::from(1);
            }
        };
        // An explicit shell is Typer's `Shells` enum, which formats as `Shells.<name>`.
        let label = match explicit_shell {
            Some(_) => format!("Shells.{shell}"),
            None => shell.to_string(),
        };
        crate::output::outln!("{label} completion installed in {}", dest.display());
        crate::output::outln!("Completion will take effect once you restart the terminal");
        return ExitCode::SUCCESS;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_cell_width_matches_rich_cells() {
        assert_eq!(cell_len("héllo wörld"), 11);
        assert_eq!(cell_len("👍🏽 thumbs"), 9);
        assert_eq!(cell_len("日本語"), 6);
        assert_eq!(cell_len("İ"), 1);
    }

    #[test]
    fn close_matches_suggests_transient_for_transients() {
        let choices = vec![
            "transient".to_string(),
            "render".to_string(),
            "stems".to_string(),
        ];
        assert_eq!(
            get_close_matches("transients", &choices, 3, 0.6),
            vec!["transient"]
        );
    }

    #[test]
    fn completion_install_reports_write_failures() {
        let home = env::temp_dir().join(format!("ableton-cli-completion-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let dest = install_script("zsh", &home, "script").unwrap().unwrap();
        assert_eq!(fs::read_to_string(&dest).unwrap(), "script");
        assert_eq!(install_script("pwsh", &home, "script"), Ok(None));

        // Files where the script folders belong make `create_dir_all` fail.
        for (shell, blocker) in [("bash", ".bash_completions"), ("fish", ".config")] {
            fs::write(home.join(blocker), "").unwrap();
            let error = install_script(shell, &home, "script").unwrap_err();
            assert!(error.starts_with("Could not write "), "{error}");
        }
        assert!(!home.join(".bashrc").exists());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn snapshot_loads_all_commands() {
        let surf = surface();
        assert_eq!(surf.root.kind, "group");
        assert!(surf.commands.contains_key("song build"));
        assert!(surf.commands.contains_key("doctor"));
    }
}
