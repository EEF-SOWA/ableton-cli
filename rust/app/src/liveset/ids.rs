//! Global pointee-ID namespace helpers, matching `liveset/ids.py`.

use super::xml::XmlNode;

pub fn is_global_id_tag(tag: &str) -> bool {
    if tag == "AutomationTarget" || tag == "Pointee" {
        return true;
    }
    if let Some(prefix) = tag.strip_suffix("ModulationTarget") {
        return prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    }
    if let Some(suffix) = tag.strip_prefix("ControllerTargets.") {
        return !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

pub fn global_id_elements(root: &XmlNode) -> Vec<&XmlNode> {
    root.iter_all()
        .into_iter()
        .filter(|el| is_global_id_tag(&el.tag))
        .collect()
}

pub fn pointee_references(root: &XmlNode) -> Vec<&str> {
    root.iter_tag("PointeeId")
        .into_iter()
        .map(|el| el.get("Value").unwrap_or(""))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_id_tags_match_pointee_families() {
        for tag in [
            "AutomationTarget",
            "ModulationTarget",
            "VolumeModulationTarget",
            "Pointee",
            "ControllerTargets.0",
            "ControllerTargets.12",
        ] {
            assert!(is_global_id_tag(tag), "{tag}");
        }
        for tag in ["FloatEvent", "KeyTrack", "ControllerTargets."] {
            assert!(!is_global_id_tag(tag), "{tag}");
        }
    }
}
