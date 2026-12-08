//! Static assets bundled into the standalone binary (ADR-001).

use std::path::Path;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/bundled_assets.rs"));
}

pub fn remote_script_files() -> &'static [(&'static str, &'static [u8])] {
    generated::REMOTE_SCRIPT_FILES
}

pub fn skill_md_bytes() -> &'static [u8] {
    generated::SKILL_MD_BYTES
}

/// Source path reported by `install-skill`: matches the checkout path when present on disk,
/// otherwise reports the bundled asset label.
pub fn skill_source_label() -> String {
    if Path::new(generated::REPO_SKILL_PATH).exists() {
        generated::REPO_SKILL_PATH.to_string()
    } else {
        "<bundled>/skills/ableton-cli/SKILL.md".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_script_and_skill_assets_are_bundled() {
        let files = remote_script_files();
        assert!(!files.is_empty());
        assert!(files.iter().any(|(path, _)| *path == "__init__.py"));
        assert!(!files.iter().any(|(path, _)| path.ends_with(".pyc")));
        assert!(!files.iter().any(|(path, _)| path.contains("__pycache__")));
        assert!(!skill_md_bytes().is_empty());
    }
}
