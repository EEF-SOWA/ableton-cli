//! Atomic `.als` save with output-path checks and integrity verification, matching `liveset/save.py`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::json;

use crate::errors::{AppError, ExitCode, Stop};
use crate::output;
use crate::pystr;

use super::document::LiveSetDocument;
use super::integrity::{check_integrity, integrity_failed};
use super::media::resolve_path_like_python;

const XML_DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn invalid_output(out_str: &str, message: impl Into<String>, hint: &str) -> Stop {
    let details = output::object(json!({ "out": out_str }));
    AppError::with_code(
        "INVALID_ARGUMENT",
        message,
        Some(hint.to_string()),
        ExitCode::InvalidArgument,
        Some(details),
    )
    .into()
}

fn parent_dir_for(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

pub fn require_new_output(source_raw: &str, out_raw: &str) -> Result<(), Stop> {
    let source_str = pystr::path_str(source_raw);
    let out_str = pystr::path_str(out_raw);
    let source_path = Path::new(&source_str);
    let out_path = Path::new(&out_str);

    if resolve_path_like_python(out_path) == resolve_path_like_python(source_path) {
        return Err(invalid_output(
            &out_str,
            "--out must differ from --path",
            "Write the edited set to a new file.",
        ));
    }
    if out_path.exists() {
        return Err(invalid_output(
            &out_str,
            format!("Output already exists: {out_str}"),
            "Choose an --out path that does not exist yet.",
        ));
    }
    let parent = parent_dir_for(out_path);
    if !parent.is_dir() {
        let parent_str = parent.to_str().unwrap_or(".");
        return Err(invalid_output(
            &out_str,
            format!("Output directory does not exist: {parent_str}"),
            "Create the directory first, normally the set's project folder.",
        ));
    }
    Ok(())
}

fn require_integrity(document: &LiveSetDocument) -> Result<(), Stop> {
    let findings: Vec<_> = check_integrity(document)
        .into_iter()
        .filter(|f| f.severity == "error")
        .collect();
    if findings.is_empty() {
        return Ok(());
    }
    let count = findings.len();
    let payloads = findings.into_iter().map(|f| f.to_payload()).collect();
    Err(integrity_failed(&document.path_str, count, payloads))
}

fn create_unique_temp(
    parent: &Path,
    out_name: &str,
) -> Result<(fs::File, PathBuf), std::io::Error> {
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{out_name}.{pid}.{seq}.tmp");
        let tmp_path = parent.join(tmp_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => return Ok((file, tmp_path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate unique temp file",
    ))
}

/// Python lets the OSError reach its generic INTERNAL_ERROR handler; the cause is kept in the message.
fn write_failed(error: std::io::Error) -> Stop {
    AppError::with_code(
        "INTERNAL_ERROR",
        format!("Unexpected internal error: {error}"),
        Some("Run with --verbose and check stderr/log-file for details.".to_string()),
        ExitCode::InternalError,
        None,
    )
    .into()
}

pub fn save_live_set(document: &LiveSetDocument, out_raw: &str) -> Result<(), Stop> {
    require_new_output(&document.path_str, out_raw)?;
    require_integrity(document)?;

    let out_str = pystr::path_str(out_raw);
    let out_path = Path::new(&out_str);
    let parent = parent_dir_for(out_path);
    let out_name = out_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("output.als");

    let mut payload = String::with_capacity(XML_DECLARATION.len() + 4096);
    payload.push_str(XML_DECLARATION);
    payload.push_str(&document.root.to_xml_string());

    let (file, tmp_path) = create_unique_temp(parent, out_name).map_err(write_failed)?;
    let write_res = (|| -> std::io::Result<()> {
        let mut encoder = GzEncoder::new(file, Compression::default());
        encoder.write_all(payload.as_bytes())?;
        let raw_file = encoder.finish()?;
        raw_file.sync_all()?;
        fs::rename(&tmp_path, out_path)?;
        Ok(())
    })();
    if let Err(error) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(write_failed(error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_failure_is_internal_error_with_cause() {
        let error = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        match write_failed(error) {
            Stop::Error(error) => {
                assert_eq!(error.code, "INTERNAL_ERROR");
                assert_eq!(error.message, "Unexpected internal error: denied");
                assert!(matches!(error.exit_code, ExitCode::InternalError));
            }
            Stop::Fallback => panic!("expected INTERNAL_ERROR"),
        }
    }
}
