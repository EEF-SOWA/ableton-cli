//! `ableton-cli-mcp`: an MCP stdio server that runs `ableton-cli` commands as tools.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::sync::{Condvar, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use clap::{Arg, ArgAction, Command as ClapCommand, value_parser};
use serde_json::{Map, Value, json};

use super::guide::{
    DESCRIBE_TOOL_NAME, FIND_TOOL_NAME, GROUPS_GUIDE_URI, ROUTING_GUIDE_URI, SERVER_INSTRUCTIONS,
    describe_tool, groups_guide_json, meta_tool_specs, routing_guide_markdown, search_tools,
};
use super::tools::{ToolSpec, all_command_groups, build_tools, command_argv, validate_arguments};
use super::{dumps_ascii, py_repr, py_truthy};

const DEFAULT_PROCESS_TIMEOUT_S: f64 = 120.0;
const INTERRUPT_GRACE_S: f64 = 10.0;
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";

#[cfg(unix)]
unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

#[derive(Clone, Debug)]
pub struct CompletedProcess {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Debug)]
pub enum RunOutcome {
    Ok(CompletedProcess),
    Timeout {
        timeout: f64,
        #[allow(dead_code)]
        output: String,
        #[allow(dead_code)]
        stderr: String,
    },
    SpawnFailed(String),
}

pub fn resolve_groups(
    groups_arg: Option<&str>,
    all_groups: bool,
    env: &BTreeMap<String, String>,
) -> Option<BTreeSet<String>> {
    if all_groups {
        return Some(all_command_groups());
    }
    let raw = groups_arg.or_else(|| env.get("ABLETON_CLI_MCP_GROUPS").map(String::as_str))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.to_ascii_lowercase();
    if normalized == "all" || normalized == "*" {
        return Some(all_command_groups());
    }
    let parsed: BTreeSet<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if parsed.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

pub fn resolve_groups_from_env(
    groups_arg: Option<&str>,
    all_groups: bool,
) -> Option<BTreeSet<String>> {
    let mut env = BTreeMap::new();
    if let Ok(val) = std::env::var("ABLETON_CLI_MCP_GROUPS") {
        env.insert("ABLETON_CLI_MCP_GROUPS".to_string(), val);
    }
    resolve_groups(groups_arg, all_groups, &env)
}

pub fn resolve_sibling_cli() -> PathBuf {
    let bin_name = if cfg!(windows) {
        "ableton-cli.exe"
    } else {
        "ableton-cli"
    };
    // Resolve symlinks so a linked binary still finds its real sibling.
    if let Ok(exe) = std::env::current_exe().and_then(std::fs::canonicalize)
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(bin_name);
        if sibling.is_file() {
            return sibling;
        }
        if dir.file_name().and_then(|n| n.to_str()) == Some("deps")
            && let Some(parent) = dir.parent()
        {
            let target_bin = parent.join(bin_name);
            if target_bin.is_file() {
                return target_bin;
            }
        }
        return sibling;
    }
    PathBuf::from(bin_name)
}

pub fn run_subprocess(argv: &[String], timeout_s: f64, grace_s: f64) -> RunOutcome {
    let Some((program, args)) = argv.split_first() else {
        return RunOutcome::SpawnFailed("empty command argv".to_string());
    };
    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => return RunOutcome::SpawnFailed(format!("failed to spawn {program}: {err}")),
    };

    let stdout_rx = read_pipe_in_background(child.stdout.take());
    let stderr_rx = read_pipe_in_background(child.stderr.take());

    // A huge timeout_ms (1e22) overflows Instant; treat it as effectively unbounded.
    let wait = Duration::try_from_secs_f64(timeout_s.max(0.0)).unwrap_or(Duration::MAX);
    let deadline = Instant::now()
        .checked_add(wait)
        .unwrap_or_else(|| Instant::now() + Duration::from_secs(100 * 365 * 24 * 3600));
    let status = match wait_until(&mut child, deadline) {
        Ok(status) => status,
        // Without a status the pid may already belong to another process, so nothing is signalled.
        Err(err) => return RunOutcome::SpawnFailed(format!("failed to wait for {program}: {err}")),
    };

    if let Some(exit) = status {
        // A grandchild can keep the pipes open after the CLI exits; the deadline still applies.
        let (Ok(stdout), Ok(stderr)) = (
            stdout_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
            stderr_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        ) else {
            return RunOutcome::Timeout {
                timeout: timeout_s,
                output: String::new(),
                stderr: String::new(),
            };
        };
        return RunOutcome::Ok(CompletedProcess {
            returncode: exit.code().unwrap_or(1),
            stdout,
            stderr,
        });
    }

    // Timeout: send SIGINT first so CLI cleanup blocks undo temporary Live state.
    #[cfg(unix)]
    {
        const SIGINT: i32 = 2;
        let pid = child.id() as i32;
        // SAFETY: `child.id()` is a live child process not yet reaped (`wait_until` returned `Ok(None)`).
        unsafe {
            kill(pid, SIGINT);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }

    let grace_deadline = Instant::now() + Duration::from_secs_f64(grace_s.max(0.0));
    let graced = wait_until(&mut child, grace_deadline).unwrap_or(None);
    if graced.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let output = stdout_rx
        .recv_timeout(grace_deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_default();
    let stderr = stderr_rx
        .recv_timeout(grace_deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_default();
    RunOutcome::Timeout {
        timeout: timeout_s,
        output,
        stderr,
    }
}

/// The child's exit status, or `None` when it still runs at `deadline`.
fn wait_until(child: &mut Child, deadline: Instant) -> io::Result<Option<ExitStatus>> {
    loop {
        let status = child.try_wait()?;
        if status.is_some() || Instant::now() >= deadline {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(15));
    }
}

fn read_pipe_in_background(pipe: Option<impl io::Read + Send + 'static>) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_string(&mut buf);
        }
        let _ = sender.send(buf);
    });
    receiver
}

fn tail_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        text.chars().skip(count - max_chars).collect()
    }
}

fn value_as_text(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        other => other.to_string(),
    }
}

pub fn call_tool(
    spec: &ToolSpec,
    arguments: &Map<String, Value>,
    cli_exe: &str,
    global_args: &[String],
    read_only: bool,
    runner: &dyn Fn(&[String], f64) -> RunOutcome,
) -> (bool, Value) {
    let mut argv = vec![
        cli_exe.to_string(),
        "--output".to_string(),
        "json".to_string(),
        "--require-confirmation".to_string(),
    ];
    argv.extend(global_args.iter().cloned());
    if read_only {
        argv.push("--read-only".to_string());
    }
    if arguments.get("confirm") == Some(&Value::Bool(true)) {
        argv.push("--yes".to_string());
    }
    if arguments.get("dry_run") == Some(&Value::Bool(true)) {
        argv.push("--dry-run".to_string());
    }
    let mut timeout = DEFAULT_PROCESS_TIMEOUT_S;
    if let Some(ms_val) = arguments.get("timeout_ms").filter(|v| py_truthy(v))
        && let Some(ms) = ms_val
            .as_f64()
            .or_else(|| ms_val.as_i64().map(|n| n as f64))
    {
        let ms_str = match ms_val {
            Value::Number(n) => n.to_string(),
            _ => ms.to_string(),
        };
        argv.push("--timeout-ms".to_string());
        argv.push(ms_str);
        timeout = ms / 1000.0 + 5.0;
    }
    argv.extend(command_argv(spec, arguments));

    let done = match runner(&argv, timeout) {
        RunOutcome::Ok(done) => done,
        RunOutcome::Timeout { timeout, .. } => {
            return (
                false,
                json!({
                    "ok": false,
                    "error": {
                        "code": "TIMEOUT",
                        "message": format!("{} did not finish in {timeout:.0} s", spec.name),
                    },
                }),
            );
        }
        RunOutcome::SpawnFailed(msg) => {
            return (
                false,
                json!({
                    "ok": false,
                    "error": {
                        "code": "CLI_OUTPUT_INVALID",
                        "message": msg,
                        "exit_code": 127,
                    },
                }),
            );
        }
    };

    match serde_json::from_str::<Value>(&done.stdout) {
        Ok(mut envelope @ Value::Object(_)) => {
            let ok = envelope.get("ok").is_some_and(py_truthy);
            // Only the --require-confirmation gate reports a side_effect; dialog errors keep their hint.
            if envelope.pointer("/error/code") == Some(&json!("CONFIRMATION_REQUIRED"))
                && envelope.pointer("/error/details/side_effect").is_some()
            {
                envelope["error"]["hint"] = json!("Pass confirm: true to run this tool.");
            }
            (ok, envelope)
        }
        _ => {
            let source = if !done.stderr.is_empty() {
                &done.stderr
            } else {
                &done.stdout
            };
            let message = tail_chars(source, 2000);
            (
                false,
                json!({
                    "ok": false,
                    "error": {
                        "code": "CLI_OUTPUT_INVALID",
                        "message": message,
                        "exit_code": done.returncode,
                    },
                }),
            )
        }
    }
}

fn format_tool_result(ok: bool, envelope: Value) -> Value {
    let text = if ok {
        dumps_ascii(envelope.get("result").unwrap_or(&Value::Null))
    } else {
        let error = envelope.get("error").and_then(Value::as_object);
        let code = error
            .and_then(|e| e.get("code"))
            .map(value_as_text)
            .unwrap_or_else(|| "None".to_string());
        let message = error
            .and_then(|e| e.get("message"))
            .map(value_as_text)
            .unwrap_or_else(|| "None".to_string());
        let mut out = format!("{code}: {message}");
        if let Some(hint) = error.and_then(|e| e.get("hint")).filter(|v| py_truthy(v)) {
            out.push_str(&format!(" Hint: {}", value_as_text(hint)));
        }
        out
    };
    json!({
        "content": [{
            "type": "text",
            "text": text,
        }],
        "structuredContent": envelope,
        "isError": !ok,
    })
}

pub struct McpServer {
    tools: Vec<ToolSpec>,
    by_name: BTreeMap<String, usize>,
    catalog: Vec<ToolSpec>,
    exposed_names: BTreeSet<String>,
    cli_exe: String,
    global_args: Vec<String>,
    read_only: bool,
}

impl McpServer {
    pub fn new(
        tools: Vec<ToolSpec>,
        all_tools: Option<Vec<ToolSpec>>,
        cli_exe: String,
        global_args: Vec<String>,
        read_only: bool,
    ) -> Self {
        let mut by_name = BTreeMap::new();
        let mut exposed_names = BTreeSet::new();
        for (idx, spec) in tools.iter().enumerate() {
            by_name.insert(spec.name.clone(), idx);
            exposed_names.insert(spec.name.clone());
        }
        let catalog = all_tools.unwrap_or_else(|| tools.clone());
        Self {
            tools,
            by_name,
            catalog,
            exposed_names,
            cli_exe,
            global_args,
            read_only,
        }
    }

    pub fn handle_line(
        &self,
        line: &str,
        runner: &dyn Fn(&[String], f64) -> RunOutcome,
    ) -> Option<Value> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {
                        "code": -32700,
                        "message": "Parse error",
                    },
                }));
            }
        };
        let Some(obj) = msg.as_object() else {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {
                    "code": -32600,
                    "message": "Invalid Request",
                },
            }));
        };
        let id = obj.get("id").cloned();
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return id.map(|req_id| {
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {
                        "code": -32600,
                        "message": "Invalid Request",
                    },
                })
            });
        };

        // Notifications have no `id` and expect no response.
        let req_id = id?;
        let params = obj.get("params").unwrap_or(&Value::Null);
        let response = match self.dispatch(method, params, runner) {
            Ok(result) => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": result,
            }),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": code,
                    "message": message,
                },
            }),
        };
        Some(response)
    }

    fn dispatch(
        &self,
        method: &str,
        params: &Value,
        runner: &dyn Fn(&[String], f64) -> RunOutcome,
    ) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => Ok(self.handle_initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.handle_list_tools()),
            "tools/call" => self.handle_call_tool(params, runner),
            "resources/list" => Ok(self.handle_list_resources()),
            "resources/read" => self.handle_read_resource(params),
            _ => Err((-32601, format!("Method not found: {method}"))),
        }
    }

    fn handle_initialize(&self, params: &Value) -> Value {
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(LATEST_PROTOCOL_VERSION);
        let version = match requested {
            "2024-11-05" | "2025-03-26" | "2025-06-18" | LATEST_PROTOCOL_VERSION => requested,
            _ => LATEST_PROTOCOL_VERSION,
        };
        json!({
            "protocolVersion": version,
            "capabilities": {
                "experimental": {},
                "resources": {
                    "subscribe": false,
                    "listChanged": false,
                },
                "tools": {
                    "listChanged": false,
                },
            },
            "serverInfo": {
                "name": "ableton-cli",
                "version": SERVER_VERSION,
            },
            "instructions": SERVER_INSTRUCTIONS,
        })
    }

    fn handle_list_tools(&self) -> Value {
        let mut all = meta_tool_specs();
        for spec in &self.tools {
            all.push(json!({
                "name": spec.name,
                "description": spec.description,
                "inputSchema": spec.input_schema,
                "annotations": spec.annotations(),
            }));
        }
        json!({ "tools": all })
    }

    fn handle_call_tool(
        &self,
        params: &Value,
        runner: &dyn Fn(&[String], f64) -> RunOutcome,
    ) -> Result<Value, (i64, String)> {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Err((-32602, "Missing tool name".to_string()));
        };
        let empty_args = Map::new();
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => &empty_args,
            Some(Value::Object(map)) => map,
            Some(_) => return Err((-32602, "Tool arguments must be an object".to_string())),
        };

        let meta_specs = meta_tool_specs();
        let schema = meta_specs
            .iter()
            .find(|spec| spec["name"] == name)
            .map(|spec| &spec["inputSchema"])
            .or_else(|| {
                self.by_name
                    .get(name)
                    .map(|&idx| &self.tools[idx].input_schema)
            });
        if let Some(schema) = schema
            && let Err(message) = validate_arguments(schema, arguments)
        {
            return Ok(json!({
                "content": [{
                    "type": "text",
                    "text": format!("Input validation error: {message}"),
                }],
                "isError": true,
            }));
        }

        if name == FIND_TOOL_NAME {
            let query = arguments
                .get("query")
                .map(value_as_text)
                .unwrap_or_default();
            let group = arguments.get("group").and_then(Value::as_str);
            let include_hidden = arguments
                .get("include_hidden")
                .map(py_truthy)
                .unwrap_or(true);
            let limit = arguments
                .get("limit")
                .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
                .unwrap_or(12);
            let result = search_tools(
                &query,
                &self.catalog,
                &self.exposed_names,
                group,
                include_hidden,
                limit,
            );
            return Ok(format_tool_result(
                true,
                json!({ "ok": true, "result": result }),
            ));
        }

        if name == DESCRIBE_TOOL_NAME {
            let tool = arguments.get("tool").map(value_as_text).unwrap_or_default();
            let (ok, envelope) = describe_tool(&tool, &self.catalog, &self.exposed_names);
            return Ok(format_tool_result(ok, envelope));
        }

        let Some(&idx) = self.by_name.get(name) else {
            let envelope = json!({
                "ok": false,
                "error": {
                    "code": "UNKNOWN_TOOL",
                    "message": format!("Unknown tool: {}", py_repr(name)),
                    "hint": format!("Call {FIND_TOOL_NAME} to search available Ableton tools."),
                },
            });
            return Ok(format_tool_result(false, envelope));
        };

        let spec = &self.tools[idx];
        let (ok, envelope) = call_tool(
            spec,
            arguments,
            &self.cli_exe,
            &self.global_args,
            self.read_only,
            runner,
        );
        Ok(format_tool_result(ok, envelope))
    }

    fn handle_list_resources(&self) -> Value {
        json!({
            "resources": [
                {
                    "name": "Ableton Live Routing Guide",
                    "uri": ROUTING_GUIDE_URI,
                    "description": "4-layer routing guide across dedicated CLI, LOM, Live menus, and offline .als editing",
                    "mimeType": "text/markdown",
                },
                {
                    "name": "Ableton CLI Command Groups",
                    "uri": GROUPS_GUIDE_URI,
                    "description": "JSON inventory of all command groups and which ones are active in this session",
                    "mimeType": "application/json",
                },
            ],
        })
    }

    fn handle_read_resource(&self, params: &Value) -> Result<Value, (i64, String)> {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return Err((-32602, "Missing resource uri".to_string()));
        };
        let text = if uri == ROUTING_GUIDE_URI {
            routing_guide_markdown()
        } else if uri == GROUPS_GUIDE_URI {
            groups_guide_json(&self.catalog, &self.exposed_names)
        } else {
            return Err((0, format!("Unknown resource URI: {uri}")));
        };
        Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/plain",
                "text": text,
            }],
        }))
    }
}

const MAX_CONCURRENT_TOOL_CALLS: usize = 40;

/// Counting semaphore around the runner, matching Python's 40-slot CapacityLimiter.
#[derive(Default)]
struct CallSlots {
    active: Mutex<usize>,
    freed: Condvar,
}

impl CallSlots {
    fn acquire(&self) -> CallSlot<'_> {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        while *active >= MAX_CONCURRENT_TOOL_CALLS {
            active = self
                .freed
                .wait(active)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *active += 1;
        CallSlot(self)
    }
}

/// Gives its slot back on drop, so a panicking runner cannot leak it.
struct CallSlot<'a>(&'a CallSlots);

impl Drop for CallSlot<'_> {
    fn drop(&mut self) {
        *self.0.active.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.freed.notify_one();
    }
}

/// Each request runs on its own thread, so a long `tools/call` does not hold up `ping` or `tools/list`.
pub fn serve_reader_writer<R: BufRead, W: Write + Send>(
    server: &McpServer,
    mut reader: R,
    writer: W,
    runner: &(dyn Fn(&[String], f64) -> RunOutcome + Sync),
) -> io::Result<()> {
    let writer = Mutex::new(writer);
    let slots = CallSlots::default();
    let limited_runner = |argv: &[String], timeout: f64| {
        let _slot = slots.acquire();
        runner(argv, timeout)
    };
    let limited_runner = &limited_runner;
    thread::scope(|scope| {
        let mut raw = Vec::new();
        loop {
            raw.clear();
            if reader.read_until(b'\n', &mut raw)? == 0 {
                break;
            }
            // Python's SDK reads stdin with errors="replace"; bad bytes then fail JSON parsing (-32700).
            let line = String::from_utf8_lossy(&raw).into_owned();
            if line.trim().is_empty() {
                continue;
            }
            let writer = &writer;
            scope.spawn(move || {
                let Some(response) = server.handle_line(&line, limited_runner) else {
                    return;
                };
                let mut encoded =
                    serde_json::to_string(&response).expect("JSON-RPC response serializes");
                encoded.push('\n');
                let mut out = writer.lock().unwrap_or_else(PoisonError::into_inner);
                // A write failure means the client is gone; stdin EOF ends the server.
                let _ = out.write_all(encoded.as_bytes()).and_then(|()| out.flush());
            });
        }
        Ok(())
    })
}

fn build_cli() -> ClapCommand {
    ClapCommand::new("ableton-cli-mcp")
        .about(concat!(
            "ableton-cli-mcp: an MCP stdio server that runs ableton-cli commands as tools.\n",
            "Each tool call runs the CLI as a subprocess with --output json, so tools keep\n",
            "the CLI's validation, JSON envelope and exit codes.",
        ))
        .arg(
            Arg::new("groups")
                .long("groups")
                .value_name("GROUPS")
                .help("Comma-separated command groups to expose (or 'all'), e.g. lom,clip,set"),
        )
        .arg(
            Arg::new("all_groups")
                .long("all-groups")
                .action(ArgAction::SetTrue)
                .help("Expose every command group including offline set, audio, and remix tools"),
        )
        .arg(
            Arg::new("read_only")
                .long("read-only")
                .action(ArgAction::SetTrue)
                .help("Expose and allow reads only"),
        )
        .arg(
            Arg::new("host")
                .long("host")
                .value_name("HOST")
                .help("Remote Script host passed to every call"),
        )
        .arg(
            Arg::new("port")
                .long("port")
                .value_name("PORT")
                .value_parser(value_parser!(i64))
                .help("Remote Script port passed to every call"),
        )
}

pub fn main() -> ExitCode {
    let matches = build_cli().get_matches();
    let groups_arg = matches.get_one::<String>("groups").map(String::as_str);
    let all_groups = matches.get_flag("all_groups");
    let read_only = matches.get_flag("read_only");
    let mut global_args = Vec::new();
    // Python skips falsy values, so `--host ""` and `--port 0` keep the CLI defaults.
    if let Some(host) = matches
        .get_one::<String>("host")
        .filter(|host| !host.is_empty())
    {
        global_args.push("--host".to_string());
        global_args.push(host.clone());
    }
    if let Some(port) = matches.get_one::<i64>("port").filter(|port| **port != 0) {
        global_args.push("--port".to_string());
        global_args.push(port.to_string());
    }

    let groups = resolve_groups_from_env(groups_arg, all_groups);
    let exposed = build_tools(groups.as_ref(), read_only);
    let all_set = all_command_groups();
    let catalog = build_tools(Some(&all_set), read_only);
    let cli_exe = resolve_sibling_cli().to_string_lossy().into_owned();
    let server = McpServer::new(exposed, Some(catalog), cli_exe, global_args, read_only);

    let runner = |argv: &[String], timeout: f64| run_subprocess(argv, timeout, INTERRUPT_GRACE_S);
    if let Err(err) = serve_reader_writer(&server, io::stdin().lock(), io::stdout(), &runner) {
        eprintln!("ableton-cli-mcp stdio error: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn all_tools_map() -> BTreeMap<String, ToolSpec> {
        let all = all_command_groups();
        build_tools(Some(&all), false)
            .into_iter()
            .map(|s| (s.name.clone(), s))
            .collect()
    }

    #[test]
    fn resolve_groups_supports_all_groups_and_env() {
        let empty = BTreeMap::new();
        assert_eq!(resolve_groups(None, false, &empty), None);
        assert_eq!(
            resolve_groups(Some("lom, set"), false, &empty),
            Some(BTreeSet::from(["lom".to_string(), "set".to_string()]))
        );
        let env_clip =
            BTreeMap::from([("ABLETON_CLI_MCP_GROUPS".to_string(), "clip,set".to_string())]);
        assert_eq!(
            resolve_groups(None, false, &env_clip),
            Some(BTreeSet::from(["clip".to_string(), "set".to_string()]))
        );
        let all_from_flag = resolve_groups(None, true, &empty).unwrap();
        let env_all = BTreeMap::from([("ABLETON_CLI_MCP_GROUPS".to_string(), "all".to_string())]);
        let all_from_env = resolve_groups(None, false, &env_all).unwrap();
        assert!(all_from_flag.contains("set"));
        assert_eq!(all_from_flag, all_from_env);
    }

    #[test]
    fn call_tool_maps_envelopes_confirmation_and_timeouts() {
        let tools = all_tools_map();
        let recorded: RefCell<Vec<(Vec<String>, f64)>> = RefCell::new(Vec::new());
        let ok_envelope = json!({ "ok": true, "result": { "pong": true } }).to_string();

        let args = serde_json::from_value::<Map<String, Value>>(json!({
            "track": 0,
            "clip": 1,
            "timeout_ms": 2000,
        }))
        .unwrap();
        let (ok, env) = call_tool(
            &tools["clip_delete"],
            &args,
            "ableton-cli",
            &["--port".to_string(), "9000".to_string()],
            false,
            &|argv, timeout| {
                recorded.borrow_mut().push((argv.to_vec(), timeout));
                RunOutcome::Ok(CompletedProcess {
                    returncode: 0,
                    stdout: ok_envelope.clone(),
                    stderr: String::new(),
                })
            },
        );
        assert!(ok);
        assert_eq!(env["result"], json!({ "pong": true }));
        let (argv, timeout) = &recorded.borrow()[0];
        assert!(argv.contains(&"--require-confirmation".to_string()));
        assert!(!argv.contains(&"--yes".to_string()));
        assert_eq!(
            argv[argv.iter().position(|x| x == "--port").unwrap() + 1],
            "9000"
        );
        assert_eq!(*timeout, 7.0);
        assert_eq!(&argv[argv.len() - 5..], &["clip", "delete", "--", "0", "1"]);

        let (ok_invalid, err_invalid) = call_tool(
            &tools["ping"],
            &Map::new(),
            "ableton-cli",
            &[],
            false,
            &|_, _| {
                RunOutcome::Ok(CompletedProcess {
                    returncode: 1,
                    stdout: "not json".to_string(),
                    stderr: "boom".to_string(),
                })
            },
        );
        assert!(!ok_invalid);
        assert_eq!(err_invalid["error"]["code"], "CLI_OUTPUT_INVALID");
        assert_eq!(err_invalid["error"]["message"], "boom");

        let (ok_timeout, err_timeout) = call_tool(
            &tools["ping"],
            &Map::new(),
            "ableton-cli",
            &[],
            false,
            &|_, timeout| RunOutcome::Timeout {
                timeout,
                output: String::new(),
                stderr: String::new(),
            },
        );
        assert!(!ok_timeout);
        assert_eq!(err_timeout["error"]["code"], "TIMEOUT");
    }

    #[test]
    fn confirmation_gate_hint_names_the_confirm_argument() {
        let tools = all_tools_map();
        let hint_for = |details: Value| {
            let stdout = json!({"ok": false, "error": {
                "code": "CONFIRMATION_REQUIRED",
                "message": "m",
                "hint": "cli hint",
                "details": details,
            }})
            .to_string();
            let (ok, envelope) = call_tool(
                &tools["live_set_open"],
                &Map::new(),
                "ableton-cli",
                &[],
                false,
                &|_, _| {
                    RunOutcome::Ok(CompletedProcess {
                        returncode: 20,
                        stdout: stdout.clone(),
                        stderr: String::new(),
                    })
                },
            );
            assert!(!ok);
            envelope["error"]["hint"].clone()
        };
        assert_eq!(
            hint_for(json!({"side_effect": {}})),
            "Pass confirm: true to run this tool."
        );
        assert_eq!(hint_for(json!({"dialog": {}})), "cli hint");
    }

    #[test]
    fn only_boolean_confirm_and_dry_run_reach_the_cli() {
        let tools = all_tools_map();
        let argv_for = |extra: Value| {
            let mut args = extra.as_object().unwrap().clone();
            args.insert("track".to_string(), json!(0));
            let recorded = RefCell::new(Vec::new());
            call_tool(
                &tools["live_menu_flatten"],
                &args,
                "ableton-cli",
                &[],
                false,
                &|argv, _| {
                    recorded.borrow_mut().extend(argv.to_vec());
                    ok_outcome()
                },
            );
            recorded.into_inner()
        };
        let has = |argv: &[String], flag: &str| argv.iter().any(|arg| arg == flag);

        let argv = argv_for(json!({"confirm": true, "dry_run": true}));
        assert!(has(&argv, "--yes") && has(&argv, "--dry-run"));
        for not_true in [json!(false), json!("true"), json!(1), json!(null)] {
            let argv = argv_for(json!({"confirm": not_true, "dry_run": not_true}));
            assert!(!has(&argv, "--yes") && !has(&argv, "--dry-run"));
        }
        assert!(!has(&argv_for(json!({"yes": true})), "--yes"));
    }

    #[test]
    fn stdio_session_handles_initialize_tools_resources_and_errors() {
        let tools = all_tools_map();
        let exposed = vec![
            tools["tracks_list"].clone(),
            tools["live_menu_freeze"].clone(),
        ];
        let catalog = vec![
            tools["tracks_list"].clone(),
            tools["live_menu_freeze"].clone(),
            tools["set_automation_write"].clone(),
        ];
        let server = McpServer::new(
            exposed,
            Some(catalog),
            "ableton-cli".to_string(),
            vec![],
            false,
        );

        let input = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}}).to_string(),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
            json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}).to_string(),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}).to_string(),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "ableton_find_tool", "arguments": {"query": "arrangement automation"}}}).to_string(),
            json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "ableton_describe_tool", "arguments": {"tool": "set automation write"}}}).to_string(),
            json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "nonexistent_tool", "arguments": {}}}).to_string(),
            json!({"jsonrpc": "2.0", "id": 7, "method": "resources/list"}).to_string(),
            json!({"jsonrpc": "2.0", "id": 8, "method": "resources/read", "params": {"uri": ROUTING_GUIDE_URI}}).to_string(),
            json!({"jsonrpc": "2.0", "id": 9, "method": "resources/read", "params": {"uri": GROUPS_GUIDE_URI}}).to_string(),
        ]
        .join("\n")
            + "\n";

        let mut output = Vec::new();
        serve_reader_writer(&server, input.as_bytes(), &mut output, &|_, _| {
            RunOutcome::Ok(CompletedProcess {
                returncode: 0,
                stdout: json!({ "ok": true, "result": { "tracks": [] } }).to_string(),
                stderr: String::new(),
            })
        })
        .unwrap();

        let mut lines: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        // Requests run concurrently, so responses can arrive in any order.
        lines.sort_by_key(|line| line["id"].as_i64());
        assert_eq!(lines.len(), 9); // notification produced no output
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "ableton-cli");
        assert_eq!(lines[1]["result"], json!({}));
        assert_eq!(lines[2]["result"]["tools"].as_array().unwrap().len(), 4);

        let find_payload: Value =
            serde_json::from_str(lines[3]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(
            find_payload["matches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["tool"] == "set_automation_write" && m["exposed"] == false)
        );

        let desc_payload: Value =
            serde_json::from_str(lines[4]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(desc_payload["tool"], "set_automation_write");
        assert_eq!(desc_payload["exposed"], false);

        assert_eq!(lines[5]["result"]["isError"], true);
        assert!(
            lines[5]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("UNKNOWN_TOOL")
        );

        let uris: BTreeSet<&str> = lines[6]["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["uri"].as_str())
            .collect();
        assert!(uris.contains(ROUTING_GUIDE_URI));
        assert!(uris.contains(GROUPS_GUIDE_URI));

        assert!(
            lines[7]["result"]["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Ableton Live CLI & MCP Routing Guide")
        );
        let groups_data: Value =
            serde_json::from_str(lines[8]["result"]["contents"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(groups_data["total_tools"], 3);
        assert_eq!(groups_data["exposed_tools"], 2);
        assert_eq!(groups_data["groups"]["set"]["exposed"], 0);
    }

    #[test]
    fn tools_call_rejects_arguments_that_fail_the_input_schema() {
        let tools = all_tools_map();
        let server = McpServer::new(
            vec![tools["clip_delete"].clone()],
            None,
            "ableton-cli".to_string(),
            vec![],
            false,
        );
        let call = |arguments: Value| {
            let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "clip_delete", "arguments": arguments}})
            .to_string();
            let response = server
                .handle_line(&line, &|_, _| {
                    panic!("invalid arguments must not run the CLI")
                })
                .unwrap();
            assert_eq!(response["result"]["isError"], true);
            response["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(
            call(json!({"track": 0, "clip": 0, "confirm": "false"})),
            "Input validation error: 'false' is not of type 'boolean'"
        );
        assert_eq!(
            call(json!({"track": 0, "clip": 0, "timeout_ms": 0})),
            "Input validation error: 0 is less than the minimum of 1"
        );
        // A missing required property outranks a deeper type error.
        assert_eq!(
            call(json!({"clip": "x"})),
            "Input validation error: 'track' is a required property"
        );
    }

    fn tracks_list_server() -> McpServer {
        let tools = all_tools_map();
        McpServer::new(
            vec![tools["tracks_list"].clone()],
            None,
            "ableton-cli".to_string(),
            vec![],
            false,
        )
    }

    fn ok_outcome() -> RunOutcome {
        RunOutcome::Ok(CompletedProcess {
            returncode: 0,
            stdout: json!({ "ok": true, "result": { "tracks": [] } }).to_string(),
            stderr: String::new(),
        })
    }

    #[test]
    fn invalid_utf8_line_answers_parse_error_and_keeps_serving() {
        let server = tracks_list_server();
        let mut input = b"\xff{\"jsonrpc\": \"2.0\", \"id\": 1, \"method\": \"ping\"}\n".to_vec();
        input.extend_from_slice(b"{\"jsonrpc\": \"2.0\", \"id\": 2, \"method\": \"ping\"}\n");

        let mut output = Vec::new();
        serve_reader_writer(&server, input.as_slice(), &mut output, &|_, _| ok_outcome()).unwrap();

        let mut lines: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        lines.sort_by_key(|line| line["id"].as_i64());
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["id"], Value::Null);
        assert_eq!(lines[0]["error"]["code"], -32700);
        assert_eq!(lines[1]["id"], 2);
        assert_eq!(lines[1]["result"], json!({}));
    }

    #[test]
    fn tools_calls_run_at_most_forty_at_once() {
        let server = tracks_list_server();
        let total = MAX_CONCURRENT_TOOL_CALLS + 10;
        let input: String = (0..total)
            .map(|id| {
                json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                    "params": {"name": "tracks_list", "arguments": {}}})
                .to_string()
                    + "\n"
            })
            .collect();

        // (active, max seen, cap reached); runners hold their slot until the cap is reached.
        let state = Mutex::new((0usize, 0usize, false));
        let changed = Condvar::new();
        let runner = |_: &[String], _: f64| {
            let mut guard = state.lock().unwrap();
            guard.0 += 1;
            guard.1 = guard.1.max(guard.0);
            if guard.0 >= MAX_CONCURRENT_TOOL_CALLS {
                guard.2 = true;
            }
            changed.notify_all();
            let (mut guard, _) = changed
                .wait_timeout_while(guard, Duration::from_secs(5), |s| !s.2)
                .unwrap();
            drop(guard);
            thread::sleep(Duration::from_millis(20));
            guard = state.lock().unwrap();
            guard.0 -= 1;
            ok_outcome()
        };

        let mut output = Vec::new();
        serve_reader_writer(&server, input.as_bytes(), &mut output, &runner).unwrap();

        let (active, max_seen, reached) = *state.lock().unwrap();
        assert_eq!(active, 0);
        assert!(reached);
        assert_eq!(max_seen, MAX_CONCURRENT_TOOL_CALLS);
        assert_eq!(String::from_utf8(output).unwrap().lines().count(), total);
    }

    #[test]
    fn server_version_is_the_cli_version() {
        // `runtime::VERSION` is in the other binary; it is this same `CARGO_PKG_VERSION`.
        let runtime = include_str!("../runtime.rs");
        assert!(runtime.contains("pub const VERSION: &str = env!(\"CARGO_PKG_VERSION\");"));
        assert_eq!(SERVER_VERSION, env!("CARGO_PKG_VERSION"));
        let contract =
            include_str!("../../../../remote_script/AbletonCliRemote/command_backend_contract.py");
        assert!(contract.contains(&format!("\nREMOTE_SCRIPT_VERSION = \"{SERVER_VERSION}\"\n")));
    }

    #[test]
    fn a_panicking_tool_call_gives_its_slot_back() {
        let slots = CallSlots::default();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _slot = slots.acquire();
            panic!("runner failed");
        }));
        assert!(result.is_err());
        assert_eq!(*slots.active.lock().unwrap(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn wait_until_reports_a_child_reaped_elsewhere() {
        unsafe extern "C" {
            fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
        }
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        // SAFETY: `pid` is this test's own unreaped child and a null status pointer is allowed.
        assert_eq!(unsafe { waitpid(pid, std::ptr::null_mut(), 0) }, pid);
        assert!(wait_until(&mut child, Instant::now()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn run_subprocess_interrupts_timed_out_child_for_cleanup() {
        let argv = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "trap 'echo cleaned; kill $pid 2>/dev/null; exit 0' INT; echo started; sleep 10 & pid=$!; wait".to_string(),
        ];
        match run_subprocess(&argv, 1.0, 3.0) {
            RunOutcome::Timeout { output, .. } => {
                assert!(output.contains("cleaned"), "output was: {output:?}");
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
    }
}
