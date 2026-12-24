//! Phase 1 plugin status & manifest compatibility (ADR-003),
//! as in `src/ableton_cli/plugins/{host,manifest,status}.py`.

use std::fs;
use std::path::Path;

use crate::config;
use crate::errors::{AppError, Stop};
use crate::pystr;

pub const PLUGIN_API_VERSION: i64 = 1;
const PLUGINS_SWITCH_ENV: &str = "ABLETON_CLI_PLUGINS";
const PLUGIN_MANIFEST_ENV: &str = "ABLETON_CLI_PLUGIN_MANIFEST";
const MANIFEST_FILE_NAME: &str = "plugins.toml";

#[derive(Clone, Debug)]
pub struct PluginHealth {
    pub enabled: bool,
    pub loaded: Vec<String>,
    pub failed: Vec<String>,
    pub out_of_sync: Vec<String>,
    pub manifest_error: Option<String>,
}

pub fn plugins_enabled() -> Result<bool, Stop> {
    let Some(raw) = std::env::var_os(PLUGINS_SWITCH_ENV) else {
        return Ok(true);
    };
    let value = raw.into_string().map_err(|_| Stop::Fallback)?;
    match value.as_str() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(AppError::config_invalid(
            format!(
                "Invalid {PLUGINS_SWITCH_ENV} value: {}",
                pystr::repr_str(&value)
            ),
            &format!("Set {PLUGINS_SWITCH_ENV} to 'on' or 'off', or unset it."),
        )
        .into()),
    }
}

pub fn plugin_manifest_path() -> Result<String, Stop> {
    if let Some(override_path) = std::env::var_os(PLUGIN_MANIFEST_ENV) {
        let text = override_path.into_string().map_err(|_| Stop::Fallback)?;
        if !text.is_empty() {
            return Ok(pystr::path_str(&text));
        }
    }
    let config_file = config::default_config_path()?;
    let parent = Path::new(&config_file)
        .parent()
        .and_then(|p| p.to_str())
        .ok_or(Stop::Fallback)?;
    Ok(pystr::path_str(&format!("{parent}/{MANIFEST_FILE_NAME}")))
}

const REQUIRED_KEYS: [&str; 4] = ["source", "rev", "distribution", "version"];
const OPTIONAL_KEYS: [&str; 1] = ["requested_ref"];

/// A `[plugins.<name>]` entry of `plugins.toml`, as in `manifest.py`.
#[derive(Clone, Debug)]
pub struct ManifestEntry {
    pub name: String,
    pub source: String,
    pub requested_ref: Option<String>,
    pub rev: String,
}

/// Reads and validates `plugins.toml` like `read_manifest`; entries are sorted by name.
pub fn read_manifest(path_str: &str) -> Result<Result<Vec<ManifestEntry>, AppError>, Stop> {
    let path = Path::new(path_str);
    if !path.exists() {
        return Ok(Ok(Vec::new()));
    }
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            return Ok(Err(manifest_invalid(
                path_str,
                &format!("cannot be read: {e}"),
            )));
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(_) => return Err(Stop::Fallback),
    };
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            return Ok(Err(manifest_invalid(
                path_str,
                &format!("cannot be read: {e}"),
            )));
        }
    };
    let mut unknown_roots: Vec<String> = table
        .keys()
        .filter(|k| k.as_str() != "plugins")
        .cloned()
        .collect();
    unknown_roots.sort();
    if !unknown_roots.is_empty() {
        let roots: Vec<&str> = unknown_roots.iter().map(String::as_str).collect();
        return Ok(Err(manifest_invalid(
            path_str,
            &format!("unknown top-level keys {}", py_str_list(&roots)),
        )));
    }
    let plugins = match table.get("plugins") {
        None => return Ok(Ok(Vec::new())),
        Some(toml::Value::Table(plugins)) => plugins,
        Some(_) => return Ok(Err(manifest_invalid(path_str, "'plugins' must be a table"))),
    };
    let mut names: Vec<&String> = plugins.keys().collect();
    names.sort();
    let mut entries = Vec::with_capacity(names.len());
    for name in names {
        match manifest_entry(path_str, name, &plugins[name.as_str()]) {
            Ok(entry) => entries.push(entry),
            Err(err) => return Ok(Err(err)),
        }
    }
    Ok(Ok(entries))
}

fn manifest_entry(path: &str, name: &str, value: &toml::Value) -> Result<ManifestEntry, AppError> {
    let toml::Value::Table(table) = value else {
        return Err(manifest_invalid(
            path,
            &format!("[plugins.{name}] must be a table"),
        ));
    };
    let mut unknown: Vec<&str> = table
        .keys()
        .map(String::as_str)
        .filter(|key| !REQUIRED_KEYS.contains(key) && !OPTIONAL_KEYS.contains(key))
        .collect();
    unknown.sort();
    let missing: Vec<&str> = REQUIRED_KEYS
        .into_iter()
        .filter(|key| !table.contains_key(*key))
        .collect();
    if !unknown.is_empty() || !missing.is_empty() {
        return Err(manifest_invalid(
            path,
            &format!(
                "[plugins.{name}] has unknown keys {}, missing {}",
                py_str_list(&unknown),
                py_str_list(&missing)
            ),
        ));
    }
    let mut values = Vec::new();
    for key in REQUIRED_KEYS.into_iter().chain(OPTIONAL_KEYS) {
        match table.get(key) {
            None => values.push(None),
            Some(toml::Value::String(text)) => values.push(Some(text.clone())),
            Some(_) => {
                return Err(manifest_invalid(
                    path,
                    &format!("[plugins.{name}].{key} must be a string"),
                ));
            }
        }
    }
    // Required keys were checked above, so only requested_ref can be None.
    let rev = values[1].clone().unwrap_or_default();
    if rev.len() != 40 || !rev.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(manifest_invalid(
            path,
            &format!("[plugins.{name}].rev must be a full 40-character commit SHA"),
        ));
    }
    Ok(ManifestEntry {
        name: name.to_string(),
        source: values[0].clone().unwrap_or_default(),
        requested_ref: values[4].clone(),
        rev,
    })
}

/// Python's `repr()` of a list of strings.
fn py_str_list(items: &[&str]) -> String {
    let reprs: Vec<String> = items.iter().map(|item| pystr::repr_str(item)).collect();
    format!("[{}]", reprs.join(", "))
}

/// A managed entry as `plugin_listing` reports it.
// shortcut: the Rust binary hosts no Python plugins, so nothing is ever installed for it;
// installed_rev/in_sync change once Rust gets plugin support.
pub fn listing_entry(enabled: bool, entry: &ManifestEntry) -> serde_json::Value {
    serde_json::json!({
        "name": entry.name,
        "state": if enabled { "not_installed" } else { "disabled" },
        "description": null,
        "distribution": null,
        "commands": [],
        "skills": [],
        "error": null,
        "managed": true,
        "source": {
            "url": entry.source,
            "requested_ref": entry.requested_ref,
            "rev": entry.rev,
        },
        "installed_rev": null,
        "in_sync": false,
    })
}

fn manifest_invalid(path: &str, problem: &str) -> AppError {
    AppError::config_invalid(
        format!("Plugin manifest {path} {problem}"),
        "Restore the file, or delete it and reinstall plugins with 'ableton-cli plugins install'.",
    )
}

/// The managed entry `name`, as `_managed_entry` in `installer.py`.
pub fn managed_entry(name: &str) -> Result<ManifestEntry, Stop> {
    let entries = read_manifest(&plugin_manifest_path()?)??;
    match entries.into_iter().find(|entry| entry.name == name) {
        Some(entry) => Ok(entry),
        None => Err(AppError::invalid_argument(
            format!("Plugin '{name}' was not installed with 'ableton-cli plugins install'"),
            "Run 'ableton-cli plugins list'. Plugins installed another way are updated and removed with the tool that installed them.",
        )
        .into()),
    }
}

/// Changing installed plugins needs the Python plugin host this binary does not have (ADR-003).
pub fn not_implemented(operation: &str, verb: &str) -> AppError {
    AppError::with_code(
        "NOT_IMPLEMENTED",
        format!(
            "{operation} is not implemented: the Rust ableton-cli cannot {verb} Python plugins"
        ),
        Some(
            "Dynamic Python plugins are not supported by this CLI. See docs/reference.md#plugins."
                .to_string(),
        ),
        crate::errors::ExitCode::ExecutionFailed,
        Some(crate::output::object(serde_json::json!({
            "reason": "not_implemented",
            "operation": operation,
        }))),
    )
}

const SHA_LEN: usize = 40;
const STDERR_TAIL: usize = 2000;

fn is_sha(text: &str) -> bool {
    text.len() == SHA_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn invalid_url(url: &str) -> AppError {
    AppError::invalid_argument(
        format!("Not a GitHub repository URL: {}", pystr::repr_str(url)),
        "Use https://github.com/<owner>/<repo>, optionally ending in /tree/<ref>.",
    )
}

fn validated_ref(git_ref: &str) -> Result<String, AppError> {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-');
    if (1..=255).contains(&git_ref.len())
        && git_ref.bytes().all(allowed)
        && !git_ref.starts_with(['-', '/'])
        && !git_ref.contains("..")
    {
        return Ok(git_ref.to_string());
    }
    Err(AppError::invalid_argument(
        format!("Invalid ref: {}", pystr::repr_str(git_ref)),
        "Use a branch name, tag name or full commit SHA.",
    ))
}

/// The path segments of a plain `https://github.com/...` URL, as `_github_path_segments`
/// (`urllib.parse.urlsplit` reduced to the parts it reads).
fn github_path_segments(url: &str) -> Result<Vec<String>, Stop> {
    let cleaned: String = pystr::strip(url)
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut scheme = String::new();
    let mut rest = cleaned.as_str();
    if let Some((head, tail)) = cleaned.split_once(':')
        && head.starts_with(|c: char| c.is_ascii_alphabetic())
        && head
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        scheme = head.to_ascii_lowercase();
        rest = tail;
    }
    let (mut netloc, mut tail) = ("", rest);
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        (netloc, tail) = after.split_at(end);
    }
    let (tail, fragment) = tail.split_once('#').unwrap_or((tail, ""));
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    // shortcut: bracketed (IPv6) hosts are refused outright; Python reports some of them as
    // INTERNAL_ERROR. Upgrade if anyone installs plugins from a bracketed host.
    let bracketed = netloc.contains(['[', ']']);
    let (user, host_info) = match netloc.rsplit_once('@') {
        Some((_, host_info)) => (true, host_info),
        None => (false, netloc),
    };
    let (host, port) = host_info.split_once(':').unwrap_or((host_info, ""));
    let has_port = match port.parse::<u32>() {
        _ if port.is_empty() => false,
        Ok(number) if port.bytes().all(|b| b.is_ascii_digit()) && number <= 65535 => true,
        // `SplitResult.port` raises `ValueError`, an unhandled error in the original.
        _ => return Err(Stop::Fallback),
    };
    if scheme != "https"
        || !host.eq_ignore_ascii_case("github.com")
        || has_port
        || user
        || bracketed
        || !query.is_empty()
        || !fragment.is_empty()
    {
        return Err(invalid_url(url).into());
    }
    Ok(path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect())
}

/// `https://github.com/<owner>/<repo>[.git][/tree/<ref>]` -> (canonical URL, ref), as `parse_github_url`.
pub fn parse_github_url(url: &str) -> Result<(String, Option<String>), Stop> {
    let segments = github_path_segments(url)?;
    let [owner, repo, rest @ ..] = segments.as_slice() else {
        return Err(invalid_url(url).into());
    };
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    let owner_ok = (1..=39).contains(&owner.len())
        && owner.starts_with(|c: char| c.is_ascii_alphanumeric())
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let repo_ok = (1..=100).contains(&repo.len())
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && repo != "."
        && repo != "..";
    if !owner_ok || !repo_ok {
        return Err(invalid_url(url).into());
    }
    let source = format!("https://github.com/{owner}/{repo}");
    match rest {
        [] => Ok((source, None)),
        [tree, git_ref @ ..] if tree == "tree" && !git_ref.is_empty() => {
            Ok((source, Some(validated_ref(&git_ref.join("/"))?)))
        }
        _ => Err(invalid_url(url).into()),
    }
}

/// True for the same repository however the URL is spelled, as `GitHubSource.matches_url`.
pub fn same_repository(url: &str, other: &str) -> bool {
    let normalize = |text: &str| {
        let text = pystr::strip(text).trim_end_matches('/');
        text.strip_suffix(".git").unwrap_or(text).to_lowercase()
    };
    normalize(url) == normalize(other)
}

/// Parses `url` and resolves the requested ref to (canonical URL, commit), as `pin_source`.
pub fn pin_source(url: &str, git_ref: Option<&str>) -> Result<(String, String), Stop> {
    let (source, url_ref) = parse_github_url(url)?;
    let option_ref = git_ref.map(validated_ref).transpose()?;
    if let (Some(url_ref), Some(option_ref)) = (&url_ref, &option_ref)
        && url_ref != option_ref
    {
        return Err(AppError::invalid_argument(
            format!(
                "The URL names ref {} but --ref is {}",
                pystr::repr_str(url_ref),
                pystr::repr_str(option_ref)
            ),
            "Give the ref in the URL or with --ref, not both.",
        )
        .into());
    }
    let requested = url_ref.or(option_ref);
    let rev = resolve_ref(&source, requested.as_deref())?;
    Ok((source, rev))
}

/// Branch, tag or SHA -> full commit SHA through `git ls-remote`, as `resolve_ref`.
fn resolve_ref(source: &str, git_ref: Option<&str>) -> Result<String, Stop> {
    if let Some(sha) = git_ref.filter(|r| is_sha(r)) {
        return Ok(sha.to_string());
    }
    let wanted = git_ref.unwrap_or("HEAD");
    let output = match std::process::Command::new("git")
        .args(["ls-remote", source, wanted])
        // A credential prompt would hang a non-interactive CLI; fail instead.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::inherit())
        .output()
    {
        Ok(output) => output,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::config_invalid(
                "'git' was not found on PATH",
                "Install git and make sure it is on PATH; plugin installs need git and uv.",
            )
            .into());
        }
        Err(_) => return Err(Stop::Fallback),
    };
    let stdout = String::from_utf8(output.stdout).map_err(|_| Stop::Fallback)?;
    if !output.status.success() {
        let stderr = String::from_utf8(output.stderr)
            .map_err(|_| Stop::Fallback)?
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let stderr = pystr::strip(&stderr);
        let tail_start = stderr
            .char_indices()
            .rev()
            .nth(STDERR_TAIL - 1)
            .map_or(0, |(index, _)| index);
        // shortcut: a git killed by a signal reports -1, not Python's -<signal>.
        let code = output.status.code().unwrap_or(-1);
        return Err(AppError::with_code(
            "PLUGIN_INSTALL_FAILED",
            format!("git ls-remote failed with exit code {code}"),
            Some("Read details.stderr; check the URL, ref and network access.".to_string()),
            crate::errors::ExitCode::ExecutionFailed,
            Some(crate::output::object(serde_json::json!({
                "tool": "git ls-remote",
                "stderr": &stderr[tail_start..],
            }))),
        )
        .into());
    }
    pick_advertised(source, wanted, &stdout)
}

/// The commit `git ls-remote` output advertises for `wanted`, best candidate first.
fn pick_advertised(source: &str, wanted: &str, stdout: &str) -> Result<String, Stop> {
    let mut advertised: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for line in stdout.lines() {
        let (sha, name) = line.split_once('\t').unwrap_or((line, ""));
        if is_sha(sha) && !name.is_empty() {
            advertised.insert(name, sha);
        }
    }
    let candidates = if wanted == "HEAD" || wanted.starts_with("refs/") {
        vec![format!("{wanted}^{{}}"), wanted.to_string()]
    } else {
        let (branch, tag) = (
            format!("refs/heads/{wanted}"),
            format!("refs/tags/{wanted}"),
        );
        if advertised.contains_key(branch.as_str()) && advertised.contains_key(tag.as_str()) {
            return Err(AppError::invalid_argument(
                format!(
                    "{} is both a branch and a tag in {source}",
                    pystr::repr_str(wanted)
                ),
                &format!("Pass refs/heads/{wanted} or refs/tags/{wanted}."),
            )
            .into());
        }
        vec![branch, format!("{tag}^{{}}"), tag]
    };
    match candidates.iter().find_map(|c| advertised.get(c.as_str())) {
        Some(sha) => Ok(sha.to_string()),
        None => Err(AppError::invalid_argument(
            format!("Ref {} was not found in {source}", pystr::repr_str(wanted)),
            "Check the branch or tag name, or pass a full commit SHA with --ref.",
        )
        .into()),
    }
}

pub fn plugin_health(enabled: bool) -> Result<PluginHealth, Stop> {
    let manifest_path = plugin_manifest_path()?;
    match read_manifest(&manifest_path)? {
        Ok(entries) => Ok(PluginHealth {
            enabled,
            loaded: Vec::new(),
            failed: Vec::new(),
            out_of_sync: entries.into_iter().map(|entry| entry.name).collect(),
            manifest_error: None,
        }),
        Err(err) => Ok(PluginHealth {
            enabled,
            loaded: Vec::new(),
            failed: Vec::new(),
            out_of_sync: Vec::new(),
            manifest_error: Some(err.message),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(text: &str) -> Result<Vec<ManifestEntry>, AppError> {
        let path = std::env::temp_dir().join(format!(
            "ableton-cli-plugins-{}-{}.toml",
            std::process::id(),
            text.len()
        ));
        fs::write(&path, text).unwrap();
        let read = read_manifest(&path.to_string_lossy()).ok().unwrap();
        fs::remove_file(&path).unwrap();
        read
    }

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn managed_entries_are_read_sorted_by_name() {
        let text = format!(
            "[plugins.zeta]\nsource = \"https://github.com/a/z\"\nrev = \"{SHA}\"\ndistribution = \"z\"\nversion = \"1\"\n\
             [plugins.alpha]\nsource = \"https://github.com/a/a\"\nrev = \"{SHA}\"\ndistribution = \"a\"\nversion = \"1\"\nrequested_ref = \"main\"\n"
        );
        let entries = manifest(&text).ok().unwrap();
        assert_eq!(entries[0].name, "alpha");
        assert_eq!(entries[0].requested_ref.as_deref(), Some("main"));
        assert_eq!(entries[1].name, "zeta");
        let listed = listing_entry(true, &entries[1]);
        assert_eq!(listed["state"], "not_installed");
        assert_eq!(listed["in_sync"], false);
        assert_eq!(listing_entry(false, &entries[1])["state"], "disabled");
    }

    #[test]
    fn invalid_entries_get_the_python_messages() {
        let err = manifest("[plugins.x]\nsource = \"s\"\nextra = 1\n")
            .err()
            .unwrap();
        assert!(err.message.ends_with(
            "[plugins.x] has unknown keys ['extra'], missing ['rev', 'distribution', 'version']"
        ));
        let text =
            "[plugins.x]\nsource = \"s\"\nrev = \"abc\"\ndistribution = \"d\"\nversion = \"1\"\n";
        let err = manifest(text).err().unwrap();
        assert!(
            err.message
                .ends_with("[plugins.x].rev must be a full 40-character commit SHA")
        );
        let err = manifest("plugins = 1\n").err().unwrap();
        assert!(err.message.ends_with("'plugins' must be a table"));
    }
    fn message(stop: Stop) -> String {
        match stop {
            Stop::Error(error) => format!("{}: {}", error.code, error.message),
            Stop::Fallback => "fallback".to_string(),
        }
    }

    #[test]
    fn github_urls_parse_like_python() {
        let ok = |url: &str| parse_github_url(url).ok().unwrap();
        assert_eq!(
            ok("https://github.com/a/b"),
            ("https://github.com/a/b".into(), None)
        );
        assert_eq!(
            ok(" HTTPS://GitHub.COM//Owner-1/re.po.git/?"),
            ("https://github.com/Owner-1/re.po".into(), None)
        );
        assert_eq!(
            ok("https://github.com/a/b/tree/feature/x"),
            ("https://github.com/a/b".into(), Some("feature/x".into()))
        );
        for url in [
            "not-a-url",
            "http://github.com/a/b",
            "github.com/a/b",
            "https://github.com:443/a/b",
            "https://u:p@github.com/a/b",
            "https://github.com/a/b?x=1",
            "https://github.com/a/b#x",
            "https://github.com/a",
            "https://github.com/-a/b",
            "https://github.com/a/.git",
            "https://github.com/a/..",
            "https://github.com/a/b/blob/x",
            "https://github.com/a/b/tree",
        ] {
            let err = message(parse_github_url(url).err().unwrap());
            assert!(
                err.starts_with("INVALID_ARGUMENT: Not a GitHub repository URL"),
                "{url}: {err}"
            );
        }
        // `SplitResult.port` raises for these, an unhandled error in Python.
        for url in ["https://github.com:abc/a/b", "http://x:99999/a"] {
            assert_eq!(
                message(parse_github_url(url).err().unwrap()),
                "fallback",
                "{url}"
            );
        }
        assert_eq!(
            message(
                parse_github_url("https://github.com/a/b/tree/x..y")
                    .err()
                    .unwrap()
            ),
            "INVALID_ARGUMENT: Invalid ref: 'x..y'"
        );
    }

    #[test]
    fn pin_source_checks_refs_before_resolving() {
        assert_eq!(
            pin_source("https://github.com/a/b", Some(SHA))
                .ok()
                .unwrap(),
            ("https://github.com/a/b".into(), SHA.into())
        );
        assert_eq!(
            message(
                pin_source("https://github.com/a/b/tree/x", Some("y"))
                    .err()
                    .unwrap()
            ),
            "INVALID_ARGUMENT: The URL names ref 'x' but --ref is 'y'"
        );
        for bad in ["", "-x", "/x", "a..b", "a b"] {
            let err = message(
                pin_source("https://github.com/a/b", Some(bad))
                    .err()
                    .unwrap(),
            );
            assert!(
                err.starts_with("INVALID_ARGUMENT: Invalid ref"),
                "{bad}: {err}"
            );
        }
        assert!(same_repository(
            " https://github.com/ACME/demo.git/",
            "https://github.com/acme/demo"
        ));
        assert!(!same_repository(
            "https://github.com/acme/demo2",
            "https://github.com/acme/demo"
        ));
    }

    #[test]
    fn advertised_refs_resolve_in_python_order() {
        let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        let listing = format!(
            "{a}\tHEAD\n{b}\trefs/heads/main\n{b}\trefs/tags/v1\n{c}\trefs/tags/v1^{{}}\n{a}\trefs/tags/main\nbad\trefs/heads/x\n"
        );
        let pick = |wanted: &str| pick_advertised("https://github.com/a/b", wanted, &listing);
        assert_eq!(pick("HEAD").ok().unwrap(), a);
        assert_eq!(pick("refs/heads/main").ok().unwrap(), b);
        // A peeled tag wins over the tag object.
        assert_eq!(pick("v1").ok().unwrap(), c);
        assert_eq!(
            message(pick("main").err().unwrap()),
            "INVALID_ARGUMENT: 'main' is both a branch and a tag in https://github.com/a/b"
        );
        assert_eq!(
            message(pick("x").err().unwrap()),
            "INVALID_ARGUMENT: Ref 'x' was not found in https://github.com/a/b"
        );
    }
}
