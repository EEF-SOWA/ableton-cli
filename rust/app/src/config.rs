//! Settings, the config file and the environment, as in `src/ableton_cli/config.py`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, Stop};
use crate::liveset::model::py_float_repr;
use crate::output;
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
    /// An integer past i64, which Python's int still holds.
    BigInt(i128),
    /// An array, table or date, by its Python type name.
    Other(&'static str),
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
            Self::BigInt(value) => value.to_string(),
            Self::Other(type_name) => type_name.to_string(),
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
            Self::BigInt(value) => value.to_string(),
            Self::Other(type_name) => {
                return Err(AppError::config_invalid(
                    format!("Unsupported value type for config serialization: {type_name}"),
                    "Use scalar TOML values for config entries.",
                )
                .into());
            }
        })
    }
}

/// A config file value read with Python's types: big integers, floats and the type of the rest.
struct FileValue(Scalar);

impl<'de> serde::Deserialize<'de> for FileValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FileValueVisitor)
    }
}

struct FileValueVisitor;

impl<'de> serde::de::Visitor<'de> for FileValueVisitor {
    type Value = FileValue;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a TOML value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<FileValue, E> {
        Ok(FileValue(Scalar::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<FileValue, E> {
        Ok(FileValue(Scalar::Int(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<FileValue, E> {
        Ok(FileValue(match i64::try_from(value) {
            Ok(value) => Scalar::Int(value),
            Err(_) => Scalar::BigInt(i128::from(value)),
        }))
    }

    fn visit_i128<E>(self, value: i128) -> Result<FileValue, E> {
        Ok(FileValue(Scalar::BigInt(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<FileValue, E> {
        Ok(FileValue(Scalar::Float(value)))
    }

    fn visit_str<E>(self, value: &str) -> Result<FileValue, E> {
        Ok(FileValue(Scalar::Str(value.to_string())))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<FileValue, A::Error> {
        while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
        Ok(FileValue(Scalar::Other("list")))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<FileValue, A::Error> {
        // The toml crate hands a date over as a one-entry map under this key.
        let mut type_name = "dict";
        while let Some(key) = map.next_key::<String>()? {
            if key == "$__toml_private_datetime" {
                let text: String = map.next_value()?;
                type_name = match (text.contains('-'), text.contains(':')) {
                    (true, true) => "datetime",
                    (true, false) => "date",
                    _ => "time",
                };
            } else {
                map.next_value::<serde::de::IgnoredAny>()?;
            }
        }
        Ok(FileValue(Scalar::Other(type_name)))
    }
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
    if cfg!(windows) {
        return Err(Stop::Fallback);
    }
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(xdg) => {
            let xdg = xdg.into_string().map_err(|_| Stop::Fallback)?;
            pystr::strip(&xdg).to_string()
        }
        None => String::new(),
    };
    let base = if base.is_empty() {
        let home = std::env::var_os("HOME")
            .and_then(|home| home.into_string().ok())
            .ok_or(Stop::Fallback)?;
        let user_dir = if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".config"
        };
        format!("{}/{user_dir}", home.trim_end_matches('/'))
    } else {
        base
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
        if let Some(value) = std::env::var_os(name) {
            let value = value.into_string().map_err(|_| Stop::Fallback)?;
            values.insert(key.to_string(), Scalar::Str(value));
        }
    }
    Ok(values)
}

fn normalize_int(name: &str, value: &Scalar) -> Result<i64, Stop> {
    match value {
        Scalar::Int(value) => Ok(*value),
        Scalar::Bool(value) => Ok(i64::from(*value)),
        Scalar::Str(text) => match pystr::parse_int(text) {
            IntParse::Value(value) => Ok(value),
            IntParse::Invalid => Err(AppError::config_invalid(
                format!("Invalid integer for '{name}': {text}"),
                FIX_VALUE_HINT,
            )
            .into()),
            IntParse::Unsupported => Err(Stop::Fallback),
        },
        // `int()` truncates; NaN is a ValueError, infinity an OverflowError that the fallback's
        // INTERNAL_ERROR already matches.
        Scalar::Float(value) if value.is_nan() => Err(AppError::config_invalid(
            format!("Invalid integer for '{name}': nan"),
            FIX_VALUE_HINT,
        )
        .into()),
        Scalar::Float(value) if value.abs() < 9e18 => Ok(value.trunc() as i64),
        // shortcut: big integers and arrays/tables/dates on known keys fall back, port them when a config needs them.
        Scalar::Float(_) | Scalar::BigInt(_) | Scalar::Other(_) => Err(Stop::Fallback),
    }
}

fn normalize_str(name: &str, value: &Scalar) -> Result<String, Stop> {
    match value {
        Scalar::Str(text) => Ok(text.clone()),
        // shortcut: Python prints `str()` of the list, dict or date; not modeled.
        Scalar::Other(_) => Err(Stop::Fallback),
        other => Err(AppError::config_invalid(
            format!("Invalid string for '{name}': {}", other.python_str()),
            FIX_VALUE_HINT,
        )
        .into()),
    }
}

fn load_file_values(path: &str) -> Result<Values, Stop> {
    if !Path::new(path).exists() {
        return Ok(Values::new());
    }
    let unreadable = || {
        Stop::from(AppError::config_invalid(
            format!("Failed to read config file: {path}"),
            "Check the TOML syntax and file permissions.",
        ))
    };
    let bytes = fs::read(path).map_err(|_| unreadable())?;
    let text = String::from_utf8(bytes).map_err(|_| Stop::Fallback)?;
    // Python's text mode reads \r\n and lone \r as \n.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    // tomllib rejects the byte order mark that the toml crate skips.
    if text.starts_with('\u{feff}') {
        return Err(unreadable());
    }
    let table: BTreeMap<String, FileValue> = match toml::from_str(&text) {
        Ok(table) => table,
        Err(_) => return Err(unreadable()),
    };
    Ok(table
        .into_iter()
        .map(|(key, FileValue(value))| (key, value))
        .collect())
}

fn settings_from_merged(merged: &Values, resolved_path: &str) -> Result<Settings, Stop> {
    let host = match merged.get("host") {
        Some(value) => normalize_str("host", value)?,
        None => "127.0.0.1".to_string(),
    };
    let port = match merged.get("port") {
        Some(value) => normalize_int("port", value)?,
        None => 8765,
    };
    let timeout_ms = match merged.get("timeout_ms") {
        Some(value) => normalize_int("timeout_ms", value)?,
        None => 15000,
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
        None => DEFAULT_PROTOCOL_VERSION,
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
    if !(1..=65535).contains(&port) {
        return Err(AppError::config_invalid(
            format!("port out of range: {port}"),
            "Use a port between 1 and 65535.",
        )
        .into());
    }
    if timeout_ms <= 0 {
        return Err(AppError::config_invalid(
            format!("timeout_ms must be positive: {timeout_ms}"),
            "Use a positive timeout in milliseconds.",
        )
        .into());
    }
    if protocol_version <= 0 {
        return Err(AppError::config_invalid(
            format!("protocol_version must be positive: {protocol_version}"),
            "Set protocol_version to 3.",
        )
        .into());
    }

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
        write_config(path, DEFAULT_CONFIG)?;
    }
    Ok(output::object(json!({
        "path": path,
        "existed": existed,
        "written": !dry_run,
        "dry_run": dry_run,
    })))
}

/// Creates the parent directories and writes the file. An I/O failure is left to the original,
/// which reports it as an internal error with a traceback.
fn write_config(path: &str, content: &str) -> Result<(), Stop> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent).map_err(|_| Stop::Fallback)?;
    }
    fs::write(path, content).map_err(|_| Stop::Fallback)
}

pub fn update_config_value(
    path: &str,
    key: &str,
    value: Scalar,
) -> Result<Map<String, Value>, Stop> {
    let mut merged = load_file_values(path)?;
    merged.insert(key.to_string(), value);
    let settings = settings_from_merged(&merged, path)?;
    write_config(path, &render_config_content(&merged)?)?;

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
        assert_eq!(normalize_int("port", &values["port"]).ok(), Some(9000));
        assert!(matches!(
            values["big"],
            Scalar::BigInt(99999999999999999999)
        ));
        for (key, type_name) in [
            ("list", "list"),
            ("d", "date"),
            ("t", "time"),
            ("dt", "datetime"),
            ("tbl", "dict"),
        ] {
            assert!(
                matches!(values[key], Scalar::Other(name) if name == type_name),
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
