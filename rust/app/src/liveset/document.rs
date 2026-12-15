//! Live Set `.als` loading, schema version validation, and document model.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::errors::{AppError, ExitCode, Stop};
use crate::output;
use crate::pystr;

use super::xml::{XmlNode, decompress_gzip, parse_xml};

const SUPPORTED_MAJOR_VERSION: &str = "5";
const SUPPORTED_MINOR_VERSION_PREFIX: &str = "12.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetVersion {
    pub major: String,
    pub minor: String,
    pub creator: String,
}

impl SetVersion {
    pub fn to_payload(&self) -> Value {
        json!({
            "major": self.major,
            "minor": self.minor,
            "creator": self.creator,
        })
    }
}

#[derive(Clone, Debug)]
pub struct LiveSetDocument {
    pub path: PathBuf,
    pub path_str: String,
    pub root: XmlNode,
    pub version: SetVersion,
}

impl LiveSetDocument {
    pub fn live_set(&self) -> &XmlNode {
        // INFALLIBLE: `load_live_set` validates `<Ableton>` contains `<LiveSet>`.
        self.root.find("LiveSet").unwrap()
    }

    pub fn live_set_mut(&mut self) -> &mut XmlNode {
        // INFALLIBLE: `load_live_set` validates `<Ableton>` contains `<LiveSet>`.
        self.root.find_mut("LiveSet").unwrap()
    }
}

pub fn set_file_invalid(path_str: &str, message: &str, cause: Option<&str>) -> Stop {
    let file_name = Path::new(path_str)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path_str);
    let mut details = serde_json::Map::new();
    details.insert("path".into(), json!(path_str));
    if let Some(c) = cause {
        details.insert("cause".into(), json!(c));
    }
    AppError::with_code(
        "SET_FILE_INVALID",
        format!("{file_name}: {message}"),
        Some("Pass a Live Set (.als) saved by Ableton Live.".to_string()),
        ExitCode::InvalidArgument,
        Some(details),
    )
    .into()
}

fn require_supported_version(path_str: &str, root: &XmlNode) -> Result<SetVersion, Stop> {
    let major = root.get("MajorVersion").unwrap_or("").to_string();
    let minor = root.get("MinorVersion").unwrap_or("").to_string();
    let creator = root.get("Creator").unwrap_or("").to_string();
    if major == SUPPORTED_MAJOR_VERSION && minor.starts_with(SUPPORTED_MINOR_VERSION_PREFIX) {
        return Ok(SetVersion {
            major,
            minor,
            creator,
        });
    }
    let file_name = Path::new(path_str)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path_str);
    let shown_minor = if minor.is_empty() {
        "<missing>"
    } else {
        &minor
    };
    let details = output::object(json!({
        "path": path_str,
        "major_version": major,
        "minor_version": minor,
        "creator": creator,
        "supported_minor_prefixes": [SUPPORTED_MINOR_VERSION_PREFIX],
    }));
    Err(AppError::with_code(
        "SET_SCHEMA_UNSUPPORTED",
        format!("{file_name}: unsupported Live Set version {shown_minor}"),
        Some("Only Live 12 sets are supported. Re-save the set in Live 12.".to_string()),
        ExitCode::InvalidArgument,
        Some(details),
    )
    .into())
}

pub fn load_live_set(raw_path: &str) -> Result<LiveSetDocument, Stop> {
    let path_str = pystr::path_str(raw_path);
    let path = PathBuf::from(&path_str);
    let is_file = fs::metadata(&path).map(|m| m.is_file()).unwrap_or(false);
    if !is_file {
        let details = output::object(json!({ "path": path_str }));
        return Err(AppError::with_code(
            "INVALID_ARGUMENT",
            format!("Live Set file not found: {path_str}"),
            Some("Pass the path of an existing .als file.".to_string()),
            ExitCode::InvalidArgument,
            Some(details),
        )
        .into());
    }
    let raw_bytes = fs::read(&path).map_err(|e| {
        set_file_invalid(
            &path_str,
            "not a gzip-compressed Live Set",
            Some(&e.to_string()),
        )
    })?;
    if !raw_bytes.is_empty() && !raw_bytes.starts_with(&[0x1f, 0x8b]) {
        let prefix = &raw_bytes[..raw_bytes.len().min(2)];
        if prefix
            .iter()
            .all(|b| (0x20..0x7f).contains(b) && *b != b'\'' && *b != b'\\')
            && let Ok(text) = std::str::from_utf8(prefix)
        {
            return Err(set_file_invalid(
                &path_str,
                "not a gzip-compressed Live Set",
                Some(&format!("Not a gzipped file (b'{text}')")),
            ));
        }
    }
    let xml_bytes = decompress_gzip(&raw_bytes)
        .map_err(|e| set_file_invalid(&path_str, "not a gzip-compressed Live Set", Some(&e)))?;
    let root = parse_xml(&xml_bytes)
        .map_err(|e| set_file_invalid(&path_str, "malformed XML", Some(&e)))?;
    if root.tag != "Ableton" || root.find("LiveSet").is_none() {
        return Err(set_file_invalid(
            &path_str,
            "root element is not <Ableton> with a <LiveSet>",
            None,
        ));
    }
    let version = require_supported_version(&path_str, &root)?;
    Ok(LiveSetDocument {
        path,
        path_str,
        root,
        version,
    })
}

/// A Live 12 document parsed from XML text, for unit tests.
#[cfg(test)]
pub fn from_xml(xml: &str) -> LiveSetDocument {
    LiveSetDocument {
        path: PathBuf::from("/tmp/Test.als"),
        path_str: "/tmp/Test.als".to_string(),
        root: parse_xml(xml.as_bytes()).unwrap(),
        version: SetVersion {
            major: "5".to_string(),
            minor: "12.0_12402".to_string(),
            creator: "Ableton Live 12.4.6".to_string(),
        },
    }
}
