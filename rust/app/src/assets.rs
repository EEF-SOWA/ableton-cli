//! Static assets bundled into the standalone binary (ADR-001).

mod generated {
    include!(concat!(env!("OUT_DIR"), "/bundled_assets.rs"));
}

pub fn remote_script_files() -> &'static [(&'static str, &'static [u8])] {
    generated::REMOTE_SCRIPT_FILES
}

pub fn skill_md_bytes() -> &'static [u8] {
    generated::SKILL_MD_BYTES
}

/// Source path reported by `install-skill`: debug builds report the checkout path when it is on
/// disk; release builds never embed that checkout path.
pub fn skill_source_label() -> String {
    #[cfg(debug_assertions)]
    if std::path::Path::new(generated::REPO_SKILL_PATH).exists() {
        return generated::REPO_SKILL_PATH.to_string();
    }
    "<bundled>/skills/ableton-cli/SKILL.md".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_label_hides_the_checkout_path_in_release_builds() {
        let bundled = skill_source_label() == "<bundled>/skills/ableton-cli/SKILL.md";
        assert_eq!(bundled, !cfg!(debug_assertions));
    }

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
