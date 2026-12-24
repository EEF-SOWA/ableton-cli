//! Settings, the config file and the environment, as in `src/ableton_cli/config.py`.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Map, Value, json};
use toml::de::{DeTable, DeValue};

use crate::atomic_file;
use crate::errors::{AppError, ExitCode, Stop};
use crate::liveset::model::py_float_repr;
use crate::output;
use crate::platform_paths::{env_text, home_from};
use crate::pystr::{self, IntParse};

const ENV_PREFIX: &str = "ABLETON_CLI_";
const FIX_VALUE_HINT: &str = "Fix the config value or pass a valid CLI option.";
const DEFAULT_PROTOCOL_VERSION: i64 = 3;

/// A value a config file, the environment or the command line can hold.
#[derive(Clone)]
pub enum Scalar {
    Int(i64),
    Bool(bool),
    Str(String),
    Float(f64),
    /// The decimal text of an integer past i64, which Python's int still holds.
    BigInt(String),
    /// An array, table or date: its Python type name and `str()`.
    Other(&'static str, String),
}

impl Scalar {
    /// `str(value)`.
    fn python_str(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::Bool(true) => "True".to_string(),
            Self::Bool(false) => "False".to_string(),
            Self::Str(value) => value.clone(),
            Self::Float(value) => py_float_repr(*value),
            Self::BigInt(text) | Self::Other(_, text) => text.clone(),
        }
    }

    /// `_serialize_toml_value`.
    fn toml_text(&self) -> Result<String, Stop> {
        Ok(match self {
            Self::Int(value) => value.to_string(),
            Self::Bool(value) => value.to_string(),
            // INFALLIBLE: a string always serializes to JSON.
            Self::Str(value) => serde_json::to_string(value).unwrap(),
            Self::Float(value) => py_float_repr(*value),
            Self::BigInt(text) => text.clone(),
            Self::Other(type_name, _) => {
                return Err(AppError::config_invalid(
                    format!("Unsupported value type for config serialization: {type_name}"),
                    "Use scalar TOML values for config entries.",
                )
                .into());
            }
        })
    }
}

/// Decimal text of the unsigned `digits` in `radix`, for integers past i64.
fn big_decimal(digits: &str, radix: u32) -> String {
    const BASE: u64 = 1_000_000_000;
    // Little-endian limbs in base 1e9.
    let mut limbs: Vec<u64> = vec![0];
    for digit in digits.chars().filter_map(|ch| ch.to_digit(radix)) {
        let mut carry = u64::from(digit);
        for limb in &mut limbs {
            let value = *limb * u64::from(radix) + carry;
            *limb = value % BASE;
            carry = value / BASE;
        }
        while carry > 0 {
            limbs.push(carry % BASE);
            carry /= BASE;
        }
    }
    let mut text = limbs[limbs.len() - 1].to_string();
    for limb in limbs.iter().rev().skip(1) {
        text.push_str(&format!("{limb:09}"));
    }
    text
}

/// `int()` of a finite float at or past 2**63 in magnitude: its exact integer value.
fn big_float_decimal(value: f64) -> String {
    let bits = value.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as usize - 1075;
    let mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
    let digits = format!("{mantissa:b}{}", "0".repeat(exponent));
    let sign = if value < 0.0 { "-" } else { "" };
    format!("{sign}{}", big_decimal(&digits, 2))
}

/// A tomllib value: `None` for what tomllib rejects but the toml crate's TOML 1.1 accepts.
fn file_scalar(value: &DeValue) -> Option<Scalar> {
    Some(match value {
        DeValue::String(text) => Scalar::Str(text.to_string()),
        DeValue::Integer(int) => match i64::from_str_radix(int.as_str(), int.radix()) {
            Ok(value) => Scalar::Int(value),
            Err(_) => {
                let text = int.as_str();
                let digits = text.trim_start_matches(['+', '-']);
                let sign = if text.starts_with('-') { "-" } else { "" };
                Scalar::BigInt(format!("{sign}{}", big_decimal(digits, int.radix())))
            }
        },
        // `as_str` is `FromStr`-ready, and an overflow is infinity as in Python.
        DeValue::Float(float) => Scalar::Float(float.as_str().parse().ok()?),
        DeValue::Boolean(flag) => Scalar::Bool(*flag),
        DeValue::Datetime(datetime) => {
            let (type_name, text) = py_datetime(datetime, false)?;
            Scalar::Other(type_name, text)
        }
        DeValue::Array(_) => Scalar::Other("list", py_repr(value)?),
        DeValue::Table(_) => Scalar::Other("dict", py_repr(value)?),
    })
}

/// `repr()` of a value nested in a list or dict.
fn py_repr(value: &DeValue) -> Option<String> {
    Some(match value {
        DeValue::String(text) => pystr::repr_str(text),
        DeValue::Datetime(datetime) => py_datetime(datetime, true)?.1,
        DeValue::Array(items) => {
            let items: Option<Vec<String>> =
                items.iter().map(|item| py_repr(item.get_ref())).collect();
            format!("[{}]", items?.join(", "))
        }
        DeValue::Table(table) => {
            // A dict keeps document order.
            let mut entries: Vec<_> = table.iter().collect();
            entries.sort_by_key(|(key, _)| key.span().start);
            let entries: Option<Vec<String>> = entries
                .into_iter()
                .map(|(key, item)| {
                    Some(format!(
                        "{}: {}",
                        pystr::repr_str(key.get_ref()),
                        py_repr(item.get_ref())?
                    ))
                })
                .collect();
            format!("{{{}}}", entries?.join(", "))
        }
        scalar => file_scalar(scalar)?.python_str(),
    })
}

/// The type name and `str()` (or `repr()`) of a tomllib date, time or datetime.
fn py_datetime(datetime: &toml::value::Datetime, repr: bool) -> Option<(&'static str, String)> {
    let time = match &datetime.time {
        // tomllib requires the seconds that TOML 1.1 makes optional.
        Some(time) => Some((
            time.hour,
            time.minute,
            time.second?,
            time.nanosecond.unwrap_or(0) / 1000,
        )),
        None => None,
    };
    let date = datetime.date.map(|date| (date.year, date.month, date.day));
    let offset_minutes = datetime.offset.map(|offset| match offset {
        toml::value::Offset::Z => 0,
        toml::value::Offset::Custom { minutes } => i64::from(minutes),
    });
    let time_str = |(hour, minute, second, micro): (u8, u8, u8, u32)| {
        let mut text = format!("{hour:02}:{minute:02}:{second:02}");
        if micro != 0 {
            text.push_str(&format!(".{micro:06}"));
        }
        text
    };
    let time_args = |(hour, minute, second, micro): (u8, u8, u8, u32)| {
        let mut text = format!("{hour}, {minute}");
        if second != 0 || micro != 0 {
            text.push_str(&format!(", {second}"));
        }
        if micro != 0 {
            text.push_str(&format!(", {micro}"));
        }
        text
    };
    Some(match (date, time) {
        (Some((year, month, day)), None) if repr => {
            ("date", format!("datetime.date({year}, {month}, {day})"))
        }
        (Some((year, month, day)), None) => ("date", format!("{year:04}-{month:02}-{day:02}")),
        (None, Some(time)) if repr => ("time", format!("datetime.time({})", time_args(time))),
        (None, Some(time)) => ("time", time_str(time)),
        (Some((year, month, day)), Some(time)) if repr => {
            let tz = match offset_minutes {
                None => String::new(),
                Some(0) => ", tzinfo=datetime.timezone.utc".to_string(),
                Some(minutes) => {
                    let seconds = minutes * 60;
                    let (days, seconds) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
                    let delta = match (days, seconds) {
                        (0, seconds) => format!("seconds={seconds}"),
                        (days, 0) => format!("days={days}"),
                        (days, seconds) => format!("days={days}, seconds={seconds}"),
                    };
                    format!(", tzinfo=datetime.timezone(datetime.timedelta({delta}))")
                }
            };
            (
                "datetime",
                format!(
                    "datetime.datetime({year}, {month}, {day}, {}{tz})",
                    time_args(time)
                ),
            )
        }
        (Some((year, month, day)), Some(time)) => {
            let tz = match offset_minutes {
                None => String::new(),
                Some(minutes) => {
                    let sign = if minutes < 0 { '-' } else { '+' };
                    format!("{sign}{:02}:{:02}", minutes.abs() / 60, minutes.abs() % 60)
                }
            };
            (
                "datetime",
                format!("{year:04}-{month:02}-{day:02} {}{tz}", time_str(time)),
            )
        }
        (None, None) => return None,
    })
}

#[derive(Clone)]
pub struct Settings {
    pub host: String,
    pub port: i64,
    pub timeout_ms: i64,
    log_level: String,
    pub log_file: Option<String>,
    pub protocol_version: i64,
    pub config_path: String,
    pub auth_token: Option<String>,
}

impl Settings {
    pub fn to_public_dict(&self) -> Map<String, Value> {
        output::object(json!({
            "host": self.host,
            "port": self.port,
            "timeout_ms": self.timeout_ms,
            "log_level": self.log_level,
            "log_file": self.log_file,
            "protocol_version": self.protocol_version,
            "config_path": self.config_path,
            "auth_token": self.auth_token.as_ref().map(|_| "***"),
        }))
    }
}

/// Values given on the command line.
#[derive(Default)]
pub struct Overrides {
    pub host: Option<String>,
    pub port: Option<i64>,
    pub timeout_ms: Option<i64>,
    pub log_file: Option<String>,
    pub protocol_version: Option<i64>,
    pub auth_token: Option<String>,
}

type Values = BTreeMap<String, Scalar>;

/// `platformdirs.user_config_dir("ableton-cli", "ableton-cli")` joined with `config.toml`.
pub fn default_config_path() -> Result<String, Stop> {
    config_path_from(std::env::consts::OS, env_text)
}

fn config_path_from(os: &str, var: impl Fn(&str) -> Option<String>) -> Result<String, Stop> {
    if os == "windows" {
        let base = match var("LOCALAPPDATA") {
            Some(base) => base,
            None => format!(r"{}\AppData\Local", home_from(true, var)?.display()),
        };
        // platformdirs nests the app name under the author on Windows.
        return Ok(format!(r"{base}\ableton-cli\ableton-cli\config.toml"));
    }
    let xdg = var("XDG_CONFIG_HOME").unwrap_or_default();
    let xdg = pystr::strip(&xdg);
    let base = if xdg.is_empty() {
        let user_dir = if os == "macos" {
            "Library/Application Support"
        } else {
            ".config"
        };
        format!("{}/{user_dir}", home_from(false, var)?.display())
    } else {
        xdg.to_string()
    };
    Ok(pystr::path_str(&format!("{base}/ableton-cli/config.toml")))
}

fn parse_env() -> Result<Values, Stop> {
    let mut values = Values::new();
    for key in [
        "host",
        "port",
        "timeout_ms",
        "log_level",
        "log_file",
        "protocol_version",
        "auth_token",
    ] {
        let name = format!("{ENV_PREFIX}{}", key.to_uppercase());
        if let Some(value) = std::env::var_os(&name) {
            let value = value.into_string().map_err(|_| {
                AppError::config_invalid(
                    format!("Environment variable {name} is not valid UTF-8"),
                    FIX_VALUE_HINT,
                )
            })?;
            values.insert(key.to_string(), Scalar::Str(value));
        }
    }
    Ok(values)
}

/// `int()` of a config value; `Big` holds the decimal text of a value past i64.
enum PyInt {
    Small(i64),
    Big(String),
}

impl std::fmt::Display for PyInt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Small(value) => value.fmt(formatter),
            Self::Big(text) => text.fmt(formatter),
        }
    }
}

fn normalize_int(name: &str, value: &Scalar) -> Result<PyInt, Stop> {
    let invalid = || -> Stop {
        AppError::config_invalid(
            format!("Invalid integer for '{name}': {}", value.python_str()),
            FIX_VALUE_HINT,
        )
        .into()
    };
    match value {
        Scalar::Int(value) => Ok(PyInt::Small(*value)),
        Scalar::Bool(value) => Ok(PyInt::Small(i64::from(*value))),
        Scalar::Str(text) => match pystr::parse_int(text) {
            IntParse::Value(value) => Ok(PyInt::Small(value)),
            IntParse::Invalid => Err(invalid()),
            // An ASCII integer that parse_int accepted the form of, but that overflows i64.
            IntParse::Unsupported => {
                let trimmed = pystr::strip(text);
                let sign = if trimmed.starts_with('-') { "-" } else { "" };
                Ok(PyInt::Big(format!("{sign}{}", big_decimal(trimmed, 10))))
            }
        },
        // `int()` truncates; NaN is a ValueError.
        Scalar::Float(value) if value.is_nan() => Err(invalid()),
        // Python's OverflowError escapes its handlers; the INTERNAL_ERROR keeps the cause.
        Scalar::Float(value) if value.is_infinite() => Err(AppError::with_code(
            "INTERNAL_ERROR",
            "Unexpected internal error: cannot convert float infinity to integer",
            Some("Run with --verbose and check stderr/log-file for details.".to_string()),
            ExitCode::InternalError,
            None,
        )
        .into()),
        Scalar::Float(value) if value.abs() < 9e18 => Ok(PyInt::Small(value.trunc() as i64)),
        Scalar::Float(value) => Ok(PyInt::Big(big_float_decimal(*value))),
        Scalar::BigInt(text) => Ok(PyInt::Big(text.clone())),
        Scalar::Other(..) => Err(invalid()),
    }
}

/// A positive `timeout_ms` or `protocol_version`.
fn require_positive(name: &str, value: PyInt, hint: &str) -> Result<i64, Stop> {
    match value {
        PyInt::Small(value) if value > 0 => Ok(value),
        // shortcut: Settings holds i64, so a positive value past it is refused where Python
        // accepts it; widen Settings if a config ever needs one.
        PyInt::Big(text) if !text.starts_with('-') => Err(AppError::config_invalid(
            format!("Invalid integer for '{name}': {text}"),
            FIX_VALUE_HINT,
        )
        .into()),
        other => {
            Err(AppError::config_invalid(format!("{name} must be positive: {other}"), hint).into())
        }
    }
}

fn normalize_str(name: &str, value: &Scalar) -> Result<String, Stop> {
    match value {
        Scalar::Str(text) => Ok(text.clone()),
        other => Err(AppError::config_invalid(
            format!("Invalid string for '{name}': {}", other.python_str()),
            FIX_VALUE_HINT,
        )
        .into()),
    }
}

fn load_file_values(path: &str) -> Result<Values, Stop> {
    const HINT: &str = "Check the TOML syntax and file permissions.";
    let unreadable = || {
        Stop::from(AppError::config_invalid(
            format!("Failed to read config file: {path}"),
            HINT,
        ))
    };
    let failed = |cause: String| {
        AppError::config_invalid(format!("Failed to read config file: {path}: {cause}"), HINT)
    };
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(Values::new());
        }
        Err(err) => return Err(failed(err.to_string()).into()),
    };
    let text = String::from_utf8(bytes).map_err(|err| failed(err.to_string()))?;
    // Python's text mode reads \r\n and lone \r as \n.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    // tomllib rejects the byte order mark that the toml crate skips.
    if text.starts_with('\u{feff}') {
        return Err(unreadable());
    }
    let table = DeTable::parse(&text).map_err(|_| unreadable())?;
    table
        .get_ref()
        .iter()
        .map(|(key, value)| {
            let value = file_scalar(value.get_ref()).ok_or_else(unreadable)?;
            Ok((key.get_ref().to_string(), value))
        })
        .collect()
}

fn settings_from_merged(merged: &Values, resolved_path: &str) -> Result<Settings, Stop> {
    let host = match merged.get("host") {
        Some(value) => normalize_str("host", value)?,
        None => "127.0.0.1".to_string(),
    };
    let port = match merged.get("port") {
        Some(value) => normalize_int("port", value)?,
        None => PyInt::Small(8765),
    };
    let timeout_ms = match merged.get("timeout_ms") {
        Some(value) => normalize_int("timeout_ms", value)?,
        None => PyInt::Small(15000),
    };
    let log_level = match merged.get("log_level") {
        Some(value) => normalize_str("log_level", value)?,
        None => "INFO".to_string(),
    };
    let log_file = merged
        .get("log_file")
        .map(|value| normalize_str("log_file", value))
        .transpose()?;
    let protocol_version = match merged.get("protocol_version") {
        Some(value) => normalize_int("protocol_version", value)?,
        None => PyInt::Small(DEFAULT_PROTOCOL_VERSION),
    };
    let auth_token = merged
        .get("auth_token")
        .map(|value| normalize_str("auth_token", value))
        .transpose()?;

    if host.is_empty() {
        return Err(AppError::config_invalid(
            "host must not be empty".to_string(),
            "Set host to a reachable IP or hostname.",
        )
        .into());
    }
    let port = match port {
        PyInt::Small(port) if (1..=65535).contains(&port) => port,
        other => {
            return Err(AppError::config_invalid(
                format!("port out of range: {other}"),
                "Use a port between 1 and 65535.",
            )
            .into());
        }
    };
    let timeout_ms = require_positive(
        "timeout_ms",
        timeout_ms,
        "Use a positive timeout in milliseconds.",
    )?;
    let protocol_version = require_positive(
        "protocol_version",
        protocol_version,
        "Set protocol_version to 3.",
    )?;

    Ok(Settings {
        host,
        port,
        timeout_ms,
        log_level,
        log_file,
        protocol_version,
        config_path: resolved_path.to_string(),
        auth_token,
    })
}

fn render_config_content(values: &Values) -> Result<String, Stop> {
    const ORDERED_KEYS: [&str; 7] = [
        "host",
        "port",
        "timeout_ms",
        "log_level",
        "log_file",
        "protocol_version",
        "auth_token",
    ];
    let known = ORDERED_KEYS
        .iter()
        .filter_map(|key| values.get_key_value(*key));
    let extra = values
        .iter()
        .filter(|(key, _)| !ORDERED_KEYS.contains(&key.as_str()));
    let mut content = String::new();
    // `BTreeMap` iterates in code point order, as `sorted()` does in the original.
    for (key, value) in known.chain(extra) {
        content.push_str(&format!("{key} = {}\n", value.toml_text()?));
    }
    Ok(content)
}

pub fn resolve_settings(overrides: Overrides, config_path: Option<&str>) -> Result<Settings, Stop> {
    let resolved_path = match config_path {
        Some(path) => pystr::path_str(path),
        None => default_config_path()?,
    };

    let mut merged = load_file_values(&resolved_path)?;
    merged.extend(parse_env()?);
    let from_command_line = [
        ("host", overrides.host.map(Scalar::Str)),
        ("port", overrides.port.map(Scalar::Int)),
        ("timeout_ms", overrides.timeout_ms.map(Scalar::Int)),
        ("log_file", overrides.log_file.map(Scalar::Str)),
        (
            "protocol_version",
            overrides.protocol_version.map(Scalar::Int),
        ),
        ("auth_token", overrides.auth_token.map(Scalar::Str)),
    ];
    for (key, value) in from_command_line {
        if let Some(value) = value {
            merged.insert(key.to_string(), value);
        }
    }
    settings_from_merged(&merged, &resolved_path)
}

const DEFAULT_CONFIG: &str = "host = \"127.0.0.1\"\nport = 8765\ntimeout_ms = 15000\nlog_level = \"INFO\"\nprotocol_version = 3\n";

pub fn init_config_file(path: &str, dry_run: bool) -> Result<Map<String, Value>, Stop> {
    let existed = Path::new(path).exists();
    if existed && !dry_run {
        // Rewriting would drop the user's port and auth_token.
        return Err(AppError::invalid_argument(
            format!("Config file already exists: {path}"),
            "Change values with 'ableton-cli config set', or delete the file first.",
        )
        .into());
    }
    if !dry_run {
        write_config(path, DEFAULT_CONFIG, false)?;
    }
    Ok(output::object(json!({
        "path": path,
        "existed": existed,
        "written": !dry_run,
        "dry_run": dry_run,
    })))
}

/// Replaces the config file; one that holds `auth_token` is readable by its owner only.
fn write_config(path: &str, content: &str, has_token: bool) -> Result<(), AppError> {
    atomic_file::write(Path::new(path), content.as_bytes(), has_token).map_err(|err| {
        AppError::config_invalid(
            format!("Failed to write config file: {path}: {err}"),
            "Check the folder's permissions and free space, or pass another --config path.",
        )
    })
}

pub fn update_config_value(
    path: &str,
    key: &str,
    value: Scalar,
) -> Result<Map<String, Value>, Stop> {
    let mut merged = load_file_values(path)?;
    merged.insert(key.to_string(), value);
    let settings = settings_from_merged(&merged, path)?;
    write_config(
        path,
        &render_config_content(&merged)?,
        merged.contains_key("auth_token"),
    )?;

    let public = settings.to_public_dict();
    Ok(output::object(json!({
        "path": path,
        "key": key,
        "value": public[key],
        "settings": public,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn read(content: &str) -> Result<Values, Stop> {
        static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ableton-cli-config-test-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(&path, content).unwrap();
        let values = load_file_values(path.to_str().unwrap());
        fs::remove_dir_all(&dir).unwrap();
        values
    }

    #[cfg(unix)]
    #[test]
    fn config_set_replaces_the_file_and_protects_the_token() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let dir = std::env::temp_dir().join(format!("ableton-cli-config-{}", std::process::id()));
        let path = dir.join("sub/config.toml");
        let text = path.to_str().unwrap();
        assert!(init_config_file(text, false).is_ok());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let inode = fs::metadata(&path).unwrap().ino();

        let token = Scalar::Str("secret".to_string());
        assert!(update_config_value(text, "auth_token", token).is_ok());
        let meta = fs::metadata(&path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_ne!(meta.ino(), inode, "the file was rewritten in place");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);

        // A later change of another key still writes the token.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(update_config_value(text, "port", Scalar::Int(9000)).is_ok());
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(fs::read_to_string(&path).unwrap().contains("secret"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_io_failures_are_config_invalid_with_path_and_cause() {
        let dir =
            std::env::temp_dir().join(format!("ableton-cli-config-io-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("file");
        fs::write(&blocker, b"host = \"\xff\"").unwrap();
        let below = blocker.join("config.toml");
        let set = |path: &Path| {
            update_config_value(path.to_str().unwrap(), "port", Scalar::Int(9000)).map(|_| ())
        };
        // Under a file, not UTF-8, and a folder.
        for (path, cause) in [
            (&below, "Failed to write config file: "),
            (&blocker, "invalid utf-8"),
            (&dir, "directory"),
        ] {
            let Err(Stop::Error(error)) = set(path) else {
                panic!("expected CONFIG_INVALID for {}", path.display());
            };
            assert_eq!(error.code, "CONFIG_INVALID");
            assert!(
                error.message.contains(path.to_str().unwrap()),
                "{}",
                error.message
            );
            assert!(error.message.contains(cause), "{}", error.message);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn default_config_path_follows_platformdirs_on_each_os() {
        let path = |os: &str, vars: &[(&str, &str)]| {
            config_path_from(os, |name| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_string())
            })
            .ok()
        };
        let local = r"C:\Users\me\AppData\Local";
        let expected = format!(r"{local}\ableton-cli\ableton-cli\config.toml");
        assert_eq!(
            path("windows", &[("LOCALAPPDATA", local)]),
            Some(expected.clone())
        );
        assert_eq!(
            path("windows", &[("USERPROFILE", r"C:\Users\me")]),
            Some(expected)
        );
        assert_eq!(path("windows", &[]), None);
        assert_eq!(
            path("macos", &[("HOME", "/Users/me/")]).as_deref(),
            Some("/Users/me/Library/Application Support/ableton-cli/config.toml")
        );
        assert_eq!(
            path("linux", &[("HOME", "/home/me")]).as_deref(),
            Some("/home/me/.config/ableton-cli/config.toml")
        );
        assert_eq!(
            path(
                "linux",
                &[("HOME", "/home/me"), ("XDG_CONFIG_HOME", " /x ")]
            )
            .as_deref(),
            Some("/x/ableton-cli/config.toml")
        );
    }

    #[test]
    fn file_values_keep_scalars_and_report_invalid_toml() {
        let values = read("port = 9000\nhost = \"h\"\nflag = true\n")
            .ok()
            .unwrap();
        assert!(matches!(values["port"], Scalar::Int(9000)));
        assert!(matches!(values["flag"], Scalar::Bool(true)));
        assert!(matches!(read("port = = 1"), Err(Stop::Error(_))));
        assert!(matches!(read("\u{feff}port = 1"), Err(Stop::Error(_))));
    }

    #[test]
    fn non_scalar_values_load_like_tomllib() {
        let values = read(
            "port = 9000.7\nbig = 99999999999999999999\nf = 1e16\nlist = [1]\nd = 2024-01-01\nt = 07:32:00\ndt = 2024-01-01T07:32:00Z\n[tbl]\nx = 1\n",
        )
        .ok()
        .unwrap();
        assert!(matches!(
            normalize_int("port", &values["port"]),
            Ok(PyInt::Small(9000))
        ));
        assert!(matches!(&values["big"], Scalar::BigInt(text) if text == "99999999999999999999"));
        for (key, type_name) in [
            ("list", "list"),
            ("d", "date"),
            ("t", "time"),
            ("dt", "datetime"),
            ("tbl", "dict"),
        ] {
            assert!(
                matches!(values[key], Scalar::Other(name, _) if name == type_name),
                "{key}"
            );
        }
        assert_eq!(values["f"].toml_text().ok().as_deref(), Some("1e+16"));
        assert_eq!(
            values["big"].toml_text().ok().as_deref(),
            Some("99999999999999999999")
        );
        match render_config_content(&values) {
            Err(Stop::Error(error)) => assert_eq!(
                error.message,
                "Unsupported value type for config serialization: date"
            ),
            _ => panic!("expected CONFIG_INVALID"),
        }
        let settings = settings_from_merged(&values, "c.toml").ok().unwrap();
        assert_eq!(settings.port, 9000);
        match normalize_str("host", &Scalar::Float(1.5)) {
            Err(Stop::Error(error)) => assert_eq!(error.message, "Invalid string for 'host': 1.5"),
            _ => panic!("expected CONFIG_INVALID"),
        }
        match normalize_int("port", &Scalar::Float(f64::NAN)) {
            Err(Stop::Error(error)) => assert_eq!(error.message, "Invalid integer for 'port': nan"),
            _ => panic!("expected CONFIG_INVALID"),
        }
    }

    fn config_error(content: &str) -> (String, String) {
        let values = read(content).ok().unwrap();
        match settings_from_merged(&values, "c.toml") {
            Err(Stop::Error(error)) => (error.code.to_string(), error.message),
            _ => panic!("expected an error for {content:?}"),
        }
    }

    #[test]
    fn known_keys_with_python_only_values_report_like_python() {
        for (content, code, message) in [
            (
                "port = [1, \"a\", true, 1.5, {y = 1, x = [nan, -0.0]}]",
                "CONFIG_INVALID",
                "Invalid integer for 'port': [1, 'a', True, 1.5, {'y': 1, 'x': [nan, -0.0]}]",
            ),
            (
                "host = [2024-01-01, 07:32:00.5, 2024-01-01T07:32:00Z, 2024-01-01T07:32:00-00:30]",
                "CONFIG_INVALID",
                "Invalid string for 'host': [datetime.date(2024, 1, 1), datetime.time(7, 32, 0, 500000), \
                 datetime.datetime(2024, 1, 1, 7, 32, tzinfo=datetime.timezone.utc), \
                 datetime.datetime(2024, 1, 1, 7, 32, tzinfo=datetime.timezone(datetime.timedelta(days=-1, seconds=84600)))]",
            ),
            (
                "host = 2024-01-01T07:32:00.123456789-05:00",
                "CONFIG_INVALID",
                "Invalid string for 'host': 2024-01-01 07:32:00.123456-05:00",
            ),
            (
                "port = 07:32:00.5",
                "CONFIG_INVALID",
                "Invalid integer for 'port': 07:32:00.500000",
            ),
            (
                "log_level = 1e400",
                "CONFIG_INVALID",
                "Invalid string for 'log_level': inf",
            ),
            (
                "port = 99999999999999999999999999999999999999999",
                "CONFIG_INVALID",
                "port out of range: 99999999999999999999999999999999999999999",
            ),
            (
                "port = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
                "CONFIG_INVALID",
                "port out of range: 22300745198530623141535718272648361505980415",
            ),
            (
                "port = 1e30",
                "CONFIG_INVALID",
                "port out of range: 1000000000000000019884624838656",
            ),
            (
                "timeout_ms = -99999999999999999999",
                "CONFIG_INVALID",
                "timeout_ms must be positive: -99999999999999999999",
            ),
            (
                "port = inf",
                "INTERNAL_ERROR",
                "Unexpected internal error: cannot convert float infinity to integer",
            ),
            (
                "timeout_ms = -inf",
                "INTERNAL_ERROR",
                "Unexpected internal error: cannot convert float infinity to integer",
            ),
        ] {
            assert_eq!(
                config_error(content),
                (code.to_string(), message.to_string()),
                "{content}"
            );
        }
        // tomllib needs the seconds that TOML 1.1 makes optional.
        assert!(matches!(read("t = 07:32"), Err(Stop::Error(_))));
        // Python accepts this; Settings holds i64 (see `require_positive`).
        assert_eq!(
            config_error("protocol_version = 99999999999999999999"),
            (
                "CONFIG_INVALID".to_string(),
                "Invalid integer for 'protocol_version': 99999999999999999999".to_string()
            )
        );
        let values = read("big = 999999999999999999999999999999999999999999")
            .ok()
            .unwrap();
        assert!(settings_from_merged(&values, "c.toml").is_ok());
        assert_eq!(
            values["big"].toml_text().ok().as_deref(),
            Some("999999999999999999999999999999999999999999")
        );
    }

    #[test]
    fn rendered_content_orders_known_keys_then_sorted_extras() {
        let mut values = Values::new();
        values.insert("zeta".to_string(), Scalar::Str("z\"".to_string()));
        values.insert("port".to_string(), Scalar::Int(1));
        values.insert("host".to_string(), Scalar::Str("h".to_string()));
        values.insert("alpha".to_string(), Scalar::Bool(true));
        assert_eq!(
            render_config_content(&values).ok().unwrap(),
            "host = \"h\"\nport = 1\nalpha = true\nzeta = \"z\\\"\"\n"
        );
    }

    #[test]
    fn invalid_settings_report_the_original_messages() {
        let mut merged = Values::new();
        merged.insert("port".to_string(), Scalar::Str("abc".to_string()));
        match settings_from_merged(&merged, "c.toml") {
            Err(Stop::Error(error)) => assert_eq!(error.message, "Invalid integer for 'port': abc"),
            _ => panic!("expected an error"),
        }
        merged.insert("port".to_string(), Scalar::Int(70000));
        match settings_from_merged(&merged, "c.toml") {
            Err(Stop::Error(error)) => assert_eq!(error.message, "port out of range: 70000"),
            _ => panic!("expected an error"),
        }
    }
}
