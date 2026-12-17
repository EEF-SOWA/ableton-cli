//! `plugins install|update|uninstall` and explicit-shell completion, checked against the
//! Python CLI's output for the same invocations.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SHA: &str = "1111111111111111111111111111111111111111";
const PEELED: &str = "3333333333333333333333333333333333333333";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ableton-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("home")).unwrap();
    dir
}

fn run(dir: &Path, path_env: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ableton-cli"))
        .args(args)
        .env("HOME", dir.join("home"))
        .env("ABLETON_CLI_PLUGIN_MANIFEST", dir.join("plugins.toml"))
        .env("_TYPER_COMPLETE_TEST_DISABLE_SHELL_DETECTION", "1")
        .env("PATH", path_env)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn json_line(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn plugin_changes_match_python_before_the_install_step() {
    let dir = scratch("plugins");
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &[
            "--output",
            "json",
            "--dry-run",
            "plugins",
            "uninstall",
            "nosuch",
        ],
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        text(&out.stdout),
        "{\"ok\": true, \"command\": \"plugins uninstall\", \"args\": {\"name\": \"nosuch\"}, \"result\": {\"command\": \"plugins uninstall\", \"remote_command\": null, \"args\": {\"name\": \"nosuch\"}, \"side_effect\": {\"kind\": \"destructive\", \"idempotent\": false, \"requires_confirmation\": true}, \"requires_confirmation\": true, \"dry_run\": true, \"will_dispatch\": false}, \"error\": null}\n"
    );
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &["--output", "json", "--plan", "plugins", "update", "nosuch"],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        text(&out.stdout),
        "{\"ok\": false, \"command\": \"plugins update\", \"args\": {\"name\": \"nosuch\", \"ref\": null}, \"result\": null, \"error\": {\"code\": \"INVALID_ARGUMENT\", \"message\": \"Plugin 'nosuch' was not installed with 'ableton-cli plugins install'\", \"hint\": \"Run 'ableton-cli plugins list'. Plugins installed another way are updated and removed with the tool that installed them.\", \"details\": null}}\n"
    );
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &["--output", "json", "plugins", "install", "not-a-url"],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        text(&out.stdout),
        "{\"ok\": false, \"command\": \"plugins install\", \"args\": {\"url\": \"not-a-url\", \"ref\": null}, \"result\": null, \"error\": {\"code\": \"INVALID_ARGUMENT\", \"message\": \"Not a GitHub repository URL: 'not-a-url'\", \"hint\": \"Use https://github.com/<owner>/<repo>, optionally ending in /tree/<ref>.\", \"details\": null}}\n"
    );

    fs::write(
        dir.join("plugins.toml"),
        format!(
            "[plugins.demo]\nsource = \"https://github.com/acme/demo\"\nrev = \"{SHA}\"\ndistribution = \"demo\"\nversion = \"1.0\"\nrequested_ref = \"v1\"\n"
        ),
    )
    .unwrap();
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &["--output", "json", "plugins", "uninstall", "demo"],
    );
    assert_eq!(out.status.code(), Some(20));
    let error = &json_line(&out)["error"];
    assert_eq!(error["code"], "NOT_IMPLEMENTED");
    assert_eq!(error["details"]["operation"], "plugins uninstall");
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &[
            "--output",
            "json",
            "--read-only",
            "plugins",
            "uninstall",
            "demo",
        ],
    );
    assert_eq!(out.status.code(), Some(20));
    assert_eq!(json_line(&out)["error"]["code"], "READ_ONLY_VIOLATION");
    let url = "https://github.com/ACME/demo.git/";
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &["--output", "json", "plugins", "install", url, "--ref", SHA],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        json_line(&out)["error"]["message"],
        "https://github.com/acme/demo is already installed as plugin 'demo'"
    );
    // Past validation the Rust binary cannot change Python plugins (ADR-003).
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &["--output", "json", "plugins", "sync"],
    );
    assert_eq!(out.status.code(), Some(20));
    assert_eq!(
        text(&out.stdout),
        "{\"ok\": false, \"command\": \"plugins sync\", \"args\": {}, \"result\": null, \"error\": {\"code\": \"NOT_IMPLEMENTED\", \"message\": \"plugins sync is not implemented: the Rust ableton-cli cannot install Python plugins\", \"hint\": \"Manage Python plugins with the Python ableton-cli ('uv tool install -e . --force' in the repository).\", \"details\": {\"reason\": \"not_implemented\", \"operation\": \"plugins sync\"}}}\n"
    );
    for (operation, args) in [
        ("plugins update", ["update", "demo", "--ref", SHA]),
        (
            "plugins install",
            ["install", "https://github.com/acme/other", "--ref", SHA],
        ),
    ] {
        let mut argv = vec!["--output", "json", "plugins"];
        argv.extend(args);
        let out = run(&dir, "/usr/bin:/bin", &argv);
        assert_eq!(out.status.code(), Some(20), "{operation}");
        let error = &json_line(&out)["error"];
        assert_eq!(error["code"], "NOT_IMPLEMENTED");
        assert_eq!(error["details"]["operation"], operation);
    }

    // `--plan` resolves the recorded ref through `git ls-remote`, as Python does.
    let stub = dir.join("stub");
    fs::create_dir_all(&stub).unwrap();
    fs::write(
        stub.join("git"),
        format!("#!/bin/sh\nprintf '{SHA}\\trefs/tags/v1\\n{PEELED}\\trefs/tags/v1^{{}}\\n'\n"),
    )
    .unwrap();
    fs::set_permissions(stub.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let out = run(
        &dir,
        &format!("{}:/usr/bin:/bin", stub.display()),
        &["--output", "json", "--plan", "plugins", "update", "demo"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stdout));
    assert_eq!(
        json_line(&out)["args"],
        serde_json::json!({
            "name": "demo",
            "ref": null,
            "source": "https://github.com/acme/demo",
            "rev": PEELED,
        })
    );
    let out = run(
        &dir,
        "/nonexistent",
        &["--output", "json", "--plan", "plugins", "update", "demo"],
    );
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(json_line(&out)["error"]["code"], "CONFIG_INVALID");
    let _ = fs::remove_dir_all(&dir);
}

const ZSH_SCRIPT: &str = "#compdef ableton-cli\n\n_ableton_cli_completion() {\n  eval $(env _TYPER_COMPLETE_ARGS=\"${words[1,$CURRENT]}\" _ABLETON_CLI_COMPLETE=complete_zsh ableton-cli)\n}\n\ncompdef _ableton_cli_completion ableton-cli";

#[test]
fn completion_options_take_an_explicit_shell_like_typer() {
    let dir = scratch("completion");
    let home = dir.join("home");
    let out = run(&dir, "/usr/bin:/bin", &["--show-completion", "zsh"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), format!("{ZSH_SCRIPT}\n"));
    let out = run(&dir, "/usr/bin:/bin", &["--show-completion=bash"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(text(&out.stdout).contains("    local IFS=$'\n'\n"));

    fs::write(home.join(".zshrc"), "export X=1\n\n").unwrap();
    for _ in 0..2 {
        let out = run(&dir, "/usr/bin:/bin", &["--install-completion", "zsh"]);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            text(&out.stdout),
            format!(
                "Shells.zsh completion installed in {}\nCompletion will take effect once you restart the terminal\n",
                home.join(".zfunc/_ableton-cli").display()
            )
        );
    }
    assert_eq!(
        fs::read_to_string(home.join(".zshrc")).unwrap(),
        "export X=1\n\n\nfpath+=~/.zfunc; autoload -Uz compinit; compinit\n\nzstyle ':completion:*' menu select\n"
    );
    assert_eq!(
        fs::read_to_string(home.join(".zfunc/_ableton-cli")).unwrap(),
        ZSH_SCRIPT
    );
    // An rc file that cannot be read is left alone, as Typer fails before writing it.
    fs::write(home.join(".zshrc"), b"\xff\xfe").unwrap();
    let out = run(&dir, "/usr/bin:/bin", &["--install-completion", "zsh"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(fs::read(home.join(".zshrc")).unwrap(), b"\xff\xfe");

    let out = run(&dir, "/usr/bin:/bin", &["--show-completion", "tcsh"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).starts_with("Usage: ableton-cli [OPTIONS] COMMAND [ARGS]...\n"));
    assert!(text(&out.stderr).contains(
        "│ Invalid value for '--show-completion': 'tcsh' is not one of 'bash', 'zsh',   │\n│ 'fish', 'powershell', 'pwsh'."
    ));
    // Click reports a missing option value without the usage lines.
    let out = run(&dir, "/usr/bin:/bin", &["--install-completion"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).starts_with("╭─ Error"));
    assert!(text(&out.stderr).contains("Option '--install-completion' requires an argument."));
    // `--version` is eager, so it runs before the shell name is checked.
    let out = run(
        &dir,
        "/usr/bin:/bin",
        &["--show-completion", "tcsh", "--version"],
    );
    assert_eq!(out.status.code(), Some(0));
    let _ = fs::remove_dir_all(&dir);
}
