use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const ISO_HOME: &str = "/tmp/ableton-cli-isolated-home";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("rust/app sits two levels under repo root")
        .to_path_buf()
}

fn ensure_isolated_home() {
    let cfg_dir = Path::new(ISO_HOME)
        .join("Library")
        .join("Application Support")
        .join("ableton-cli");
    fs::create_dir_all(&cfg_dir).expect("create isolated config dir");
    fs::write(
        cfg_dir.join("config.toml"),
        "host = \"127.0.0.1\"\nport = 19999\ntimeout_ms = 150\nlog_level = \"INFO\"\nprotocol_version = 3\n",
    )
    .expect("write isolated config.toml");
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create sandbox dir");
    for entry in fs::read_dir(src).expect("read dir") {
        let entry = entry.expect("dir entry");
        let ty = entry.file_type().expect("file type");
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy fixture file");
        }
    }
}

fn matches_pattern_line(expected: &str, actual: &str) -> bool {
    let parts: Vec<&str> = expected.split("[..]").collect();
    if parts.len() == 1 {
        return expected == actual;
    }
    let Some(mut rest) = actual.strip_prefix(parts[0]) else {
        return false;
    };
    for part in &parts[1..parts.len() - 1] {
        let Some(idx) = rest.find(part) else {
            return false;
        };
        rest = &rest[idx + part.len()..];
    }
    rest.ends_with(parts[parts.len() - 1])
}

fn matches_text(expected: &str, actual: &str) -> bool {
    if expected == actual {
        return true;
    }
    let exp_lines: Vec<&str> = expected.lines().collect();
    let act_lines: Vec<&str> = actual.lines().collect();
    if expected.ends_with('\n') != actual.ends_with('\n') {
        return false;
    }
    if exp_lines.len() != act_lines.len() {
        return false;
    }
    exp_lines
        .iter()
        .zip(act_lines.iter())
        .all(|(e, a)| matches_pattern_line(e, a))
}

fn verify_out_dir(expected_root: &Path, sandbox_root: &Path, rel: &Path, case_name: &str) {
    for entry in fs::read_dir(expected_root.join(rel)).expect("read .out dir") {
        let entry = entry.expect("out entry");
        let child_rel = rel.join(entry.file_name());
        if entry.file_type().expect("out type").is_dir() {
            verify_out_dir(expected_root, sandbox_root, &child_rel, case_name);
        } else {
            let exp =
                fs::read_to_string(expected_root.join(&child_rel)).expect("read expected out file");
            let act_path = sandbox_root.join(&child_rel);
            let act = fs::read_to_string(&act_path).unwrap_or_else(|e| {
                panic!(
                    "{case_name}: missing expected output file {}: {e}",
                    act_path.display()
                )
            });
            assert!(
                matches_text(&exp, &act),
                "{case_name}: file {} mismatch\nexpected:\n{exp}\nactual:\n{act}",
                child_rel.display()
            );
        }
    }
}

fn run_one_case(
    toml_path: &Path,
    bin_path: &Path,
    files_dir: &Path,
    isolated_path: &str,
    counter: &AtomicUsize,
) -> Result<(), String> {
    let name = toml_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();
    let base = toml_path.with_extension("");
    let raw = fs::read_to_string(toml_path).map_err(|e| format!("{name}: read toml: {e}"))?;
    let parsed: toml::Value =
        toml::from_str(&raw).map_err(|e| format!("{name}: parse toml: {e}"))?;

    let args: Vec<String> = parsed
        .get("args")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let expected_code = parsed
        .get("status")
        .and_then(|s| s.get("code"))
        .and_then(|v| v.as_integer())
        .unwrap_or(0) as i32;
    let sandbox = parsed
        .get("fs")
        .and_then(|f| f.get("sandbox"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mut env_add: BTreeMap<String, String> = BTreeMap::new();
    if let Some(table) = parsed
        .get("env")
        .and_then(|e| e.get("add"))
        .and_then(|v| v.as_table())
    {
        for (k, v) in table {
            if let Some(s) = v.as_str() {
                env_add.insert(k.clone(), s.to_string());
            }
        }
    }

    let id = counter.fetch_add(1, Ordering::Relaxed);
    let sandbox_dir =
        env::temp_dir().join(format!("ableton-cli-appcase-{}-{id}", std::process::id()));
    if sandbox {
        if sandbox_dir.exists() {
            let _ = fs::remove_dir_all(&sandbox_dir);
        }
        copy_dir_recursive(files_dir, &sandbox_dir);
    }

    let mut cmd = Command::new(bin_path);
    cmd.args(&args)
        .env_remove("CODEX_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env("HOME", ISO_HOME)
        .env("ABLETON_CLI_HOST", "127.0.0.1")
        .env("ABLETON_CLI_PORT", "19999")
        .env("ABLETON_CLI_TIMEOUT_MS", "150")
        .env("_TYPER_COMPLETE_TEST_DISABLE_SHELL_DETECTION", "1")
        .env("PATH", isolated_path);
    for (k, v) in &env_add {
        cmd.env(k, v);
    }
    if sandbox {
        cmd.current_dir(&sandbox_dir);
    }

    let stdin_path = base.with_extension("stdin");
    let stdin_bytes = if stdin_path.exists() {
        cmd.stdin(Stdio::piped());
        Some(fs::read(&stdin_path).map_err(|e| format!("{name}: read stdin: {e}"))?)
    } else {
        cmd.stdin(Stdio::null());
        None
    };
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("{name}: spawn binary: {e}"))?;
    if let Some(bytes) = stdin_bytes
        && let Some(mut pipe) = child.stdin.take()
    {
        let _ = pipe.write_all(&bytes);
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("{name}: wait output: {e}"))?;

    let actual_code = output.status.code().unwrap_or(-1);
    let actual_stdout = String::from_utf8_lossy(&output.stdout);
    let actual_stderr = String::from_utf8_lossy(&output.stderr);

    let cwd_str = if sandbox {
        fs::canonicalize(&sandbox_dir)
            .unwrap_or_else(|_| sandbox_dir.clone())
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };
    let exp_stdout = fs::read_to_string(base.with_extension("stdout"))
        .unwrap_or_default()
        .replace("[CWD]", &cwd_str);
    let exp_stderr = fs::read_to_string(base.with_extension("stderr"))
        .unwrap_or_default()
        .replace("[CWD]", &cwd_str);

    let mut err_msg = None;
    if actual_code != expected_code {
        err_msg = Some(format!(
            "{name}: exit code expected {expected_code}, got {actual_code}\nstderr:\n{actual_stderr}"
        ));
    } else if !matches_text(&exp_stdout, &actual_stdout) {
        err_msg = Some(format!(
            "{name}: stdout mismatch\nexpected:\n{exp_stdout}\nactual:\n{actual_stdout}"
        ));
    } else if !matches_text(&exp_stderr, &actual_stderr) {
        err_msg = Some(format!(
            "{name}: stderr mismatch\nexpected:\n{exp_stderr}\nactual:\n{actual_stderr}"
        ));
    }

    let out_dir = base.with_extension("out");
    if err_msg.is_none() && out_dir.exists() && sandbox {
        verify_out_dir(&out_dir, &sandbox_dir, Path::new(""), &name);
    }

    if sandbox {
        let _ = fs::remove_dir_all(&sandbox_dir);
    }

    match err_msg {
        Some(msg) => Err(msg),
        None => Ok(()),
    }
}

#[test]
fn app_cases_match_pure_rust_binary() {
    ensure_isolated_home();
    let root = repo_root();
    let cases_dir = root.join("rust").join("app-cases");
    let files_dir = cases_dir.join("files");
    let bin_path = Path::new(env!("CARGO_BIN_EXE_ableton-cli"));

    let orig_path = env::var("PATH").unwrap_or_default();
    let isolated_bin = root.join("rust").join("isolated-bin");
    let isolated_path = format!("{}:{orig_path}", isolated_bin.display());

    let mut cases: Vec<PathBuf> = fs::read_dir(&cases_dir)
        .expect("read app-cases")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("toml"))
        .collect();
    cases.sort();
    assert_eq!(cases.len(), 809, "expected 809 recorded cases");

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(4);
    let chunk_size = cases.len().div_ceil(workers);
    let counter = AtomicUsize::new(0);

    let mut failures = Vec::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in cases.chunks(chunk_size) {
            let isolated_path = &isolated_path;
            let files_dir = &files_dir;
            let counter = &counter;
            handles.push(scope.spawn(move || {
                let mut local_failures = Vec::new();
                for path in chunk {
                    if let Err(msg) =
                        run_one_case(path, bin_path, files_dir, isolated_path, counter)
                    {
                        local_failures.push(msg);
                    }
                }
                local_failures
            }));
        }
        for h in handles {
            failures.extend(h.join().expect("worker thread"));
        }
    });

    assert!(
        failures.is_empty(),
        "{} / {} app-cases failed:\n{}",
        failures.len(),
        cases.len(),
        failures
            .into_iter()
            .take(10)
            .collect::<Vec<_>>()
            .join("\n---\n")
    );
}

#[test]
fn closed_stdout_exits_1_without_a_panic() {
    // Click exits 1 silently on EPIPE; a Rust println! would panic with exit 101.
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ableton-cli"))
        .arg("--help")
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
