//! `doctor` diagnostics, as in `src/ableton_cli/doctor.py`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::{Map, Value, json};

use crate::assets;
use crate::capabilities;
use crate::client::AbletonClient;
use crate::command_registry;
use crate::config::Settings;
use crate::installer::{REMOTE_SCRIPT_CONFIG_FILENAME, REMOTE_SCRIPT_DIR_NAME};
use crate::output;
use crate::platform_paths::PlatformPaths;
use crate::plugins::PluginHealth;
use crate::runtime::VERSION;

#[derive(Clone, Debug)]
struct DoctorCheck {
    name: &'static str,
    status: &'static str,
    hint: Option<String>,
    details: Map<String, Value>,
}

impl DoctorCheck {
    fn pass(name: &'static str, details: Map<String, Value>) -> Self {
        Self {
            name,
            status: "PASS",
            hint: None,
            details,
        }
    }

    fn warn(name: &'static str, hint: impl Into<String>, details: Map<String, Value>) -> Self {
        Self {
            name,
            status: "WARN",
            hint: Some(hint.into()),
            details,
        }
    }

    fn fail(name: &'static str, hint: impl Into<String>, details: Map<String, Value>) -> Self {
        Self {
            name,
            status: "FAIL",
            hint: Some(hint.into()),
            details,
        }
    }

    fn to_value(&self) -> Value {
        json!({
            "name": self.name,
            "status": self.status,
            "hint": self.hint,
            "details": Value::Object(self.details.clone()),
        })
    }
}

fn collect_installed_snapshot(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == "__pycache__" {
            continue;
        }
        if path.is_dir() {
            collect_installed_snapshot(root, &path, out);
        } else if path.is_file() {
            if name.ends_with(".pyc") || name == REMOTE_SCRIPT_CONFIG_FILENAME {
                continue;
            }
            if let Ok(rel) = path.strip_prefix(root)
                && let Ok(bytes) = fs::read(&path)
            {
                let rel_key = rel.to_string_lossy().replace('\\', "/");
                out.insert(rel_key, bytes);
            }
        }
    }
}

fn remote_script_freshness_check(installed_paths: &[String]) -> DoctorCheck {
    if installed_paths.is_empty() {
        return DoctorCheck::warn(
            "remote_script_up_to_date",
            "Freshness check skipped because Remote Script files were not found.",
            Map::new(),
        );
    }

    let bundled = assets::remote_script_files();
    if bundled.is_empty() {
        return DoctorCheck::warn(
            "remote_script_up_to_date",
            "Packaged Remote Script source was not found; freshness check skipped.",
            output::object(json!({"installed_paths": installed_paths})),
        );
    }

    let packaged: BTreeMap<&str, &[u8]> = bundled.iter().copied().collect();
    let mut stale: Vec<Value> = Vec::new();

    for installed_path in installed_paths {
        let mut installed = BTreeMap::new();
        let root = Path::new(installed_path);
        collect_installed_snapshot(root, root, &mut installed);

        let mut changed: Vec<String> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let mut extra: Vec<String> = Vec::new();

        for (&name, &pkg_bytes) in &packaged {
            match installed.get(name) {
                Some(inst_bytes) if inst_bytes.as_slice() != pkg_bytes => {
                    changed.push(name.to_string());
                }
                None => missing.push(name.to_string()),
                _ => {}
            }
        }
        for name in installed.keys() {
            if !packaged.contains_key(name.as_str()) {
                extra.push(name.clone());
            }
        }

        if !changed.is_empty() || !missing.is_empty() || !extra.is_empty() {
            stale.push(json!({
                "path": installed_path,
                "changed": changed,
                "missing": missing,
                "extra": extra,
            }));
        }
    }

    if !stale.is_empty() {
        return DoctorCheck::warn(
            "remote_script_up_to_date",
            "Installed Remote Script differs from the packaged one. Run 'ableton-cli install-remote-script --yes' and restart Ableton Live.",
            output::object(json!({"stale_paths": stale})),
        );
    }

    DoctorCheck::pass(
        "remote_script_up_to_date",
        output::object(json!({
            "checked_paths": installed_paths,
            "file_count": packaged.len(),
        })),
    )
}

fn plugins_check(health: &PluginHealth) -> DoctorCheck {
    let details = output::object(json!({
        "enabled": health.enabled,
        "loaded": health.loaded,
        "failed": health.failed,
        "out_of_sync": health.out_of_sync,
        "manifest_error": health.manifest_error,
    }));
    if health.manifest_error.is_some() {
        return DoctorCheck::fail(
            "plugins",
            "Fix or delete the plugin manifest (plugins.toml).",
            details,
        );
    }
    if !health.failed.is_empty() {
        return DoctorCheck::fail(
            "plugins",
            "Run 'ableton-cli plugins info <name>' for each failed plugin.",
            details,
        );
    }
    if !health.out_of_sync.is_empty() {
        return DoctorCheck::fail(
            "plugins",
            "Run 'ableton-cli plugins sync' to reinstall them.",
            details,
        );
    }
    if !health.enabled {
        return DoctorCheck::warn(
            "plugins",
            "Plugins are disabled by ABLETON_CLI_PLUGINS=off.",
            details,
        );
    }
    DoctorCheck::pass("plugins", details)
}

fn remote_checks(settings: &Settings, ping_result: &Map<String, Value>) -> Vec<DoctorCheck> {
    let mut checks = Vec::new();
    let remote_protocol = ping_result
        .get("protocol_version")
        .cloned()
        .unwrap_or(Value::Null);
    let remote_script_version = ping_result
        .get("remote_script_version")
        .cloned()
        .unwrap_or(Value::Null);

    checks.push(DoctorCheck::pass(
        "remote_ping",
        output::object(json!({
            "host": settings.host,
            "port": settings.port,
            "protocol_version": remote_protocol,
            "remote_script_version": remote_script_version,
        })),
    ));

    let proto_details = output::object(json!({
        "cli_protocol_version": settings.protocol_version,
        "remote_protocol_version": remote_protocol,
    }));
    if remote_protocol != Value::Number(settings.protocol_version.into()) {
        checks.push(DoctorCheck::fail(
            "protocol_version",
            "Align protocol_version between CLI and Remote Script (use --protocol-version or 'ableton-cli config set protocol_version <n>').",
            proto_details,
        ));
    } else {
        checks.push(DoctorCheck::pass("protocol_version", proto_details));
    }

    let version_details = output::object(json!({
        "cli_version": VERSION,
        "remote_script_version": remote_script_version,
    }));
    if remote_script_version.as_str() != Some(VERSION) {
        checks.push(DoctorCheck::fail(
            "remote_script_version",
            "The Remote Script running in Live is not the one bundled with this CLI. Run 'ableton-cli install-remote-script --yes' and restart Ableton Live.",
            version_details,
        ));
    } else {
        checks.push(DoctorCheck::pass("remote_script_version", version_details));
    }

    match capabilities::parse_supported_commands(ping_result) {
        Ok(supported) => {
            let missing = capabilities::missing_required_commands(&supported);
            let sorted_supported: Vec<String> = supported.iter().cloned().collect();
            let details = output::object(json!({
                "required_command_count": command_registry::required_remote_commands().len(),
                "supported_command_count": supported.len(),
                "missing_commands": missing,
                "supported_commands": sorted_supported,
                "command_set_hash": ping_result.get("command_set_hash").cloned().unwrap_or(Value::Null),
            }));
            if !missing.is_empty() {
                checks.push(DoctorCheck::fail(
                    "remote_capabilities",
                    "Remote Script command set is incomplete. Reinstall Remote Script and restart Ableton Live.",
                    details,
                ));
            } else {
                checks.push(DoctorCheck::pass("remote_capabilities", details));
            }
        }
        Err(exc) => {
            checks.push(DoctorCheck::fail(
                "remote_capabilities",
                exc.hint.unwrap_or_else(|| {
                    "Remote Script capability payload is incompatible with this CLI version."
                        .to_string()
                }),
                output::object(json!({
                    "error_code": exc.code,
                    "message": exc.message,
                    "supported_commands": [],
                })),
            ));
        }
    }

    checks
}

struct LiveDialogInfo {
    message: String,
    buttons: Vec<String>,
    recovery: bool,
}

#[cfg(target_os = "macos")]
fn read_live_dialog_for_doctor() -> Option<LiveDialogInfo> {
    const READ_SCRIPT: &str = r#"
tell application "System Events"
  if not (exists process "Live") then return ""
  tell process "Live"
    if (count of windows) is 0 then return ""
    set g to missing value
    try
      set g to group 1 of window 1
    end try
    if g is missing value then return ""
    set out to ""
    repeat with t in (every static text of g)
      set out to out & "T|" & (value of t as text) & linefeed
    end repeat
    repeat with b in (every button of g)
      set label to description of b
      if label is missing value then set label to title of b
      if label is missing value then set label to name of b
      set out to out & "B|" & (label as text) & linefeed
    end repeat
    return out
  end tell
end tell
"#;

    let output = Command::new("osascript")
        .args(["-e", READ_SCRIPT])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut messages: Vec<String> = Vec::new();
    let mut buttons: Vec<String> = Vec::new();
    for line in stdout.lines() {
        let Some((kind, text)) = line.split_once('|') else {
            continue;
        };
        if kind == "T" && !messages.iter().any(|m| m == text) {
            messages.push(text.to_string());
        } else if kind == "B" && !text.is_empty() {
            buttons.push(text.to_string());
        }
    }
    if buttons.is_empty() {
        return None;
    }
    let message = messages.join(" ");
    let lower_msg = message.to_lowercase();
    let has_recover_word = lower_msg.contains("recover") || lower_msg.contains("복구");
    let has_recover_btn = buttons.iter().any(|b| {
        let lb = b.to_lowercase();
        matches!(lb.as_str(), "yes" | "recover" | "예" | "복구")
    });
    Some(LiveDialogInfo {
        message,
        buttons,
        recovery: has_recover_word && has_recover_btn,
    })
}

#[cfg(not(target_os = "macos"))]
fn read_live_dialog_for_doctor() -> Option<LiveDialogInfo> {
    None
}

pub fn run_doctor(
    settings: &Settings,
    platform_paths: &PlatformPaths,
    plugin_health: &PluginHealth,
) -> Map<String, Value> {
    let mut checks: Vec<DoctorCheck> = Vec::new();

    let config_path = if settings.config_path.is_empty() {
        None
    } else {
        Some(Path::new(&settings.config_path))
    };
    if let Some(path) = config_path
        && path.exists()
    {
        checks.push(DoctorCheck::pass(
            "config_file",
            output::object(json!({"path": settings.config_path, "exists": true})),
        ));
    } else {
        checks.push(DoctorCheck::warn(
            "config_file",
            "Run 'ableton-cli config init' to create a config file.",
            output::object(json!({
                "path": config_path.map(|_| settings.config_path.as_str()),
                "exists": false,
            })),
        ));
    }

    let host_port_details = output::object(json!({
        "host": settings.host,
        "port": settings.port,
        "timeout_ms": settings.timeout_ms,
    }));
    if (1..=65535).contains(&settings.port) {
        checks.push(DoctorCheck::pass("host_port", host_port_details));
    } else {
        checks.push(DoctorCheck::fail(
            "host_port",
            "Fix host/port configuration before retrying.",
            host_port_details,
        ));
    }

    if settings.timeout_ms < 5000 {
        checks.push(DoctorCheck::warn(
            "timeout_ms",
            "Configured timeout is low for heavy/batch workflows. Use --timeout-ms >= 5000 or run 'ableton-cli config set timeout_ms 15000'.",
            output::object(json!({
                "timeout_ms": settings.timeout_ms,
                "recommended_min_timeout_ms": 5000,
            })),
        ));
    } else {
        checks.push(DoctorCheck::pass(
            "timeout_ms",
            output::object(json!({"timeout_ms": settings.timeout_ms})),
        ));
    }

    let candidates = platform_paths.remote_script_candidate_dirs();
    let installed_paths: Vec<String> = candidates
        .iter()
        .map(|dir| dir.join(REMOTE_SCRIPT_DIR_NAME))
        .filter(|path| path.exists())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();

    if !installed_paths.is_empty() {
        checks.push(DoctorCheck::pass(
            "remote_script_files",
            output::object(json!({"installed_paths": installed_paths})),
        ));
    } else {
        let candidate_paths: Vec<String> = candidates
            .iter()
            .map(|dir| {
                dir.join(REMOTE_SCRIPT_DIR_NAME)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        checks.push(DoctorCheck::warn(
            "remote_script_files",
            "Run 'ableton-cli install-remote-script --yes' to install the Remote Script.",
            output::object(json!({
                "installed_paths": [],
                "candidates": candidate_paths,
            })),
        ));
    }

    if !installed_paths.is_empty() {
        let mut invalid_entrypoints: Vec<String> = Vec::new();
        let mut valid_entrypoints: Vec<String> = Vec::new();
        for installed_path in &installed_paths {
            let init_py = Path::new(installed_path).join("__init__.py");
            if !init_py.exists() {
                invalid_entrypoints.push(format!("{installed_path} (__init__.py missing)"));
                continue;
            }
            match fs::read_to_string(&init_py) {
                Err(_) => {
                    invalid_entrypoints.push(format!("{installed_path} (__init__.py unreadable)"));
                }
                Ok(source) if !source.contains("def create_instance") => {
                    invalid_entrypoints.push(format!("{installed_path} (create_instance missing)"));
                }
                Ok(_) => valid_entrypoints.push(installed_path.clone()),
            }
        }
        if !invalid_entrypoints.is_empty() {
            checks.push(DoctorCheck::fail(
                "remote_script_entrypoint",
                "Remote Script entrypoint is invalid. Re-run 'ableton-cli install-remote-script --yes' and restart Ableton Live.",
                output::object(json!({
                    "invalid_paths": invalid_entrypoints,
                    "valid_paths": valid_entrypoints,
                })),
            ));
        } else {
            checks.push(DoctorCheck::pass(
                "remote_script_entrypoint",
                output::object(json!({"valid_paths": valid_entrypoints})),
            ));
        }
    } else {
        checks.push(DoctorCheck::warn(
            "remote_script_entrypoint",
            "Entrypoint check skipped because Remote Script files were not found.",
            Map::new(),
        ));
    }

    checks.push(remote_script_freshness_check(&installed_paths));
    checks.push(plugins_check(plugin_health));

    let ping_outcome = AbletonClient::new(settings.clone(), None, None, false)
        .and_then(|mut client| client.ping());
    match ping_outcome {
        Ok(ping_result) => {
            checks.extend(remote_checks(settings, &ping_result));
        }
        Err(exc) => {
            checks.push(DoctorCheck::fail(
                "remote_ping",
                exc.hint.unwrap_or_else(|| {
                    "Start Ableton Live and enable the Remote Script.".to_string()
                }),
                output::object(json!({
                    "error_code": exc.code,
                    "message": exc.message,
                    "host": settings.host,
                    "port": settings.port,
                })),
            ));
            if let Some(dialog) = read_live_dialog_for_doctor() {
                let tail = if dialog.recovery {
                    "Run 'ableton-cli live-dialog recover' to answer it."
                } else {
                    "Answer the dialog in Live."
                };
                checks.push(DoctorCheck::fail(
                    "live_dialog",
                    format!(
                        "Live is waiting on a dialog and has not loaded the Remote Script. {tail}"
                    ),
                    output::object(json!({
                        "message": dialog.message,
                        "buttons": dialog.buttons,
                        "recovery": dialog.recovery,
                    })),
                ));
            }
            checks.push(DoctorCheck::warn(
                "protocol_version",
                "Protocol check skipped because remote endpoint was unreachable.",
                output::object(json!({"cli_protocol_version": settings.protocol_version})),
            ));
            checks.push(DoctorCheck::warn(
                "remote_script_version",
                "Version check skipped because remote endpoint was unreachable.",
                output::object(json!({"cli_version": VERSION})),
            ));
            checks.push(DoctorCheck::warn(
                "remote_capabilities",
                "Capability check skipped because remote endpoint was unreachable.",
                Map::new(),
            ));
        }
    }

    let pass = checks.iter().filter(|c| c.status == "PASS").count();
    let warn = checks.iter().filter(|c| c.status == "WARN").count();
    let fail = checks.iter().filter(|c| c.status == "FAIL").count();

    output::object(json!({
        "summary": {
            "pass": pass,
            "warn": warn,
            "fail": fail,
        },
        "checks": checks.iter().map(DoctorCheck::to_value).collect::<Vec<_>>(),
    }))
}

pub fn format_doctor_human(result: &Map<String, Value>) -> String {
    let summary = result.get("summary").and_then(Value::as_object);
    let pass = summary
        .and_then(|s| s.get("pass"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let warn = summary
        .and_then(|s| s.get("warn"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let fail = summary
        .and_then(|s| s.get("fail"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let mut lines = vec![
        "Doctor Results".to_string(),
        format!("PASS={pass} WARN={warn} FAIL={fail}"),
    ];

    if let Some(Value::Array(checks)) = result.get("checks") {
        for check in checks {
            let Some(obj) = check.as_object() else {
                continue;
            };
            let status = obj
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("UNKNOWN");
            let name = obj.get("name").and_then(Value::as_str).unwrap_or("unknown");
            lines.push(format!("[{status}] {name}"));
            if let Some(hint) = obj
                .get("hint")
                .and_then(Value::as_str)
                .filter(|h| !h.is_empty())
            {
                lines.push(format!("hint: {hint}"));
            }
        }
    }

    lines.join("\n")
}
