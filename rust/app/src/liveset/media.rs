//! Sample-reference checks for `set lint` and project root discovery, matching `liveset/media.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::output;

use super::document::LiveSetDocument;
use super::findings::{Finding, listed_details};
use super::xml::XmlNode;

pub const PROJECT_INFO_DIR: &str = "Ableton Project Info";
pub const PROJECT_RELATIVE: &str = "3";

#[derive(Clone, Debug)]
pub struct MediaScan {
    pub findings: Vec<Finding>,
    pub summary: Value,
}

/// Resolves `path` like Python's `Path.resolve(strict=False)`.
pub fn resolve_path_like_python(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut resolved = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::Prefix(p) => resolved.push(p.as_os_str()),
            Component::RootDir => resolved.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let candidate = resolved.join("..");
                if let Ok(canon) = std::fs::canonicalize(&candidate) {
                    resolved = canon;
                } else {
                    resolved.pop();
                }
            }
            Component::Normal(part) => {
                let candidate = resolved.join(part);
                if let Ok(canon) = std::fs::canonicalize(&candidate) {
                    resolved = canon;
                } else {
                    resolved = candidate;
                }
            }
        }
    }
    resolved
}

pub fn find_project_root(set_path: &Path) -> Option<PathBuf> {
    let parent = match set_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let start = resolve_path_like_python(parent);
    for dir in start.ancestors() {
        if dir.join(PROJECT_INFO_DIR).is_dir() {
            return Some(dir.to_path_buf());
        }
    }
    None
}

fn value_of<'a>(file_ref: &'a XmlNode, tag: &str) -> &'a str {
    file_ref
        .child(tag)
        .and_then(|el| el.get("Value"))
        .unwrap_or("")
}

fn sample_refs(document: &LiveSetDocument) -> BTreeSet<(String, String, String)> {
    let mut refs = BTreeSet::new();
    for file_ref in document.root.findall(".//SampleRef/FileRef") {
        let kind = value_of(file_ref, "RelativePathType").to_string();
        let rel = value_of(file_ref, "RelativePath").to_string();
        let abs = value_of(file_ref, "Path").to_string();
        if !rel.is_empty() || !abs.is_empty() {
            refs.insert((kind, rel, abs));
        }
    }
    refs
}

fn project_problem(relative_path: &str, project_root: Option<&Path>) -> Option<&'static str> {
    let Some(root) = project_root else {
        return Some("project_root_not_found");
    };
    if !root.join(relative_path).is_file() {
        return Some("media_missing");
    }
    None
}

fn posix_file_name(rel_path: &str) -> &str {
    rel_path.rsplit('/').next().unwrap_or(rel_path)
}

pub fn scan_media(document: &LiveSetDocument) -> MediaScan {
    let project_root = find_project_root(&document.path);
    let refs = sample_refs(document);

    let mut project = BTreeSet::new();
    let mut unchecked: BTreeMap<String, usize> = BTreeMap::new();
    for (kind, rel, _) in &refs {
        if kind == PROJECT_RELATIVE && !rel.is_empty() {
            project.insert(rel.clone());
        } else {
            *unchecked.entry(kind.clone()).or_insert(0) += 1;
        }
    }

    let mut missing_root_files = Vec::new();
    let mut missing_media_files = Vec::new();
    for rel in &project {
        match project_problem(rel, project_root.as_deref()) {
            Some("project_root_not_found") => {
                missing_root_files.push(json!({
                    "relative_path": rel,
                    "file_name": posix_file_name(rel),
                }));
            }
            Some("media_missing") => {
                missing_media_files.push(json!({
                    "relative_path": rel,
                    "file_name": posix_file_name(rel),
                }));
            }
            _ => {}
        }
    }

    let mut findings = Vec::new();
    if !missing_root_files.is_empty() {
        findings.push(Finding {
            severity: "warning",
            code: "project_root_not_found",
            message: "No 'Ableton Project Info' folder above the set; project-relative samples cannot be resolved.",
            details: listed_details("files", missing_root_files),
        });
    }
    if !missing_media_files.is_empty() {
        findings.push(Finding {
            severity: "warning",
            code: "media_missing",
            message: "Project samples were not found in the project folder.",
            details: listed_details("files", missing_media_files),
        });
    }

    let unchecked_count: usize = unchecked.values().sum();
    let unchecked_map = output::object(
        serde_json::to_value(&unchecked).unwrap_or_else(|_| Value::Object(Default::default())),
    );
    let summary = json!({
        "checked_count": project.len(),
        "unchecked_count": unchecked_count,
        "unchecked_by_relative_path_type": Value::Object(unchecked_map),
    });

    MediaScan { findings, summary }
}
