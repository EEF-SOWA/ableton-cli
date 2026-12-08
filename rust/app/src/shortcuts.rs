//! Keyboard shortcut lookup, as in `src/ableton_cli/shortcuts.py`.

use serde_json::{Map, Value, json};

use crate::output;
use crate::pystr;

/// `docs/shortcuts.md`, embedded so the binary needs no checkout (ADR-001).
const TABLE: &str = include_str!("../../../docs/shortcuts.md");

#[derive(Clone)]
struct Shortcut {
    section: String,
    action: String,
    windows: String,
    mac: String,
}

impl Shortcut {
    fn to_value(&self) -> Value {
        json!({
            "section": self.section,
            "action": self.action,
            "windows": self.windows,
            "mac": self.mac,
        })
    }
}

pub struct Search {
    query: Option<String>,
    section: Option<String>,
    total_matches: usize,
    shortcuts: Vec<Shortcut>,
}

impl Search {
    fn has_more(&self) -> bool {
        self.shortcuts.len() < self.total_matches
    }

    pub fn returned(&self) -> usize {
        self.shortcuts.len()
    }

    pub fn to_object(&self) -> Map<String, Value> {
        output::object(json!({
            "query": self.query,
            "section": self.section,
            "total_matches": self.total_matches,
            "returned": self.returned(),
            "has_more": self.has_more(),
            "shortcuts": self.shortcuts.iter().map(Shortcut::to_value).collect::<Vec<_>>(),
        }))
    }

    pub fn format_human(&self) -> String {
        if self.shortcuts.is_empty() {
            return "No shortcut matched.".to_string();
        }
        let mut lines: Vec<String> = self
            .shortcuts
            .iter()
            .map(|row| format!("{}  ->  {}  [{}]", row.action, row.mac, row.section))
            .collect();
        if self.has_more() {
            lines.push(format!(
                "... {} matches, raise --limit to see more.",
                self.total_matches
            ));
        }
        lines.join("\n")
    }
}

/// `^\|([^|]+)\|([^|]+)\|([^|]+)\|$`: the three cells of a table row.
fn table_row(line: &str) -> Option<[&str; 3]> {
    let cells: Vec<&str> = line
        .strip_prefix('|')?
        .strip_suffix('|')?
        .split('|')
        .collect();
    match cells[..] {
        [action, windows, mac] if !action.is_empty() && !windows.is_empty() && !mac.is_empty() => {
            Some([action, windows, mac])
        }
        _ => None,
    }
}

fn load_shortcuts(table: &str) -> Vec<Shortcut> {
    let mut shortcuts = Vec::new();
    let mut section = "";
    for line in table.lines() {
        if let Some(heading) = line
            .strip_prefix("## ")
            .filter(|heading| !heading.is_empty())
        {
            section = pystr::strip(heading);
            continue;
        }
        let Some([action, windows, mac]) = table_row(line) else {
            continue;
        };
        let action = pystr::strip(action);
        if section.is_empty() || action == "Action" || action == "---" {
            continue;
        }
        shortcuts.push(Shortcut {
            section: section.to_string(),
            action: action.to_string(),
            windows: pystr::strip(windows).to_string(),
            mac: pystr::strip(mac).to_string(),
        });
    }
    shortcuts
}

/// `re.sub(r"[^a-z0-9]", "", value.casefold())`.
fn normalize(value: &str) -> String {
    pystr::casefold(value)
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

pub fn search_shortcuts(
    query: Option<&str>,
    section: Option<&str>,
    limit: Option<usize>,
) -> Search {
    search(&load_shortcuts(TABLE), query, section, limit)
}

fn search(
    rows: &[Shortcut],
    query: Option<&str>,
    section: Option<&str>,
    limit: Option<usize>,
) -> Search {
    let needle = query
        .filter(|query| !query.is_empty())
        .map(normalize)
        .unwrap_or_default();
    let wanted_section = section
        .filter(|section| !section.is_empty())
        .map(pystr::casefold);

    let matched: Vec<&Shortcut> = rows
        .iter()
        .filter(|row| {
            wanted_section
                .as_ref()
                .is_none_or(|wanted| pystr::casefold(&row.section).contains(wanted.as_str()))
                && normalize(&format!("{} {} {}", row.action, row.windows, row.mac))
                    .contains(&needle)
        })
        .collect();
    let returned = limit.map_or(matched.len(), |limit| limit.min(matched.len()));
    Search {
        query: query.map(str::to_string),
        section: section.map(str::to_string),
        total_matches: matched.len(),
        shortcuts: matched[..returned].iter().map(|&row| row.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Title\n| Action | W | M |\n\n## 1 Views\n\n| Action | Windows | Mac |\n| --- | --- | --- |\n| Toggle Full Screen | F11 | Ctrl + Cmd + F |\n| Bad row | only two |\n| Hide Mixer | Ctrl + Alt + M | Cmd + Option + M |\n\n## 2 Edit\n| Copy | Ctrl + C | Cmd + C |\n";

    #[test]
    fn load_skips_headers_separators_and_rows_before_a_section() {
        let rows = load_shortcuts(SAMPLE);
        let actions: Vec<&str> = rows.iter().map(|row| row.action.as_str()).collect();
        assert_eq!(actions, ["Toggle Full Screen", "Hide Mixer", "Copy"]);
        assert_eq!(rows[2].section, "2 Edit");
    }

    #[test]
    fn search_filters_by_section_and_normalized_query() {
        let rows = load_shortcuts(SAMPLE);
        let found = search(&rows, Some("CMD + Option + M"), None, None);
        assert_eq!(found.total_matches, 1);
        assert_eq!(found.shortcuts[0].action, "Hide Mixer");
        let in_section = search(&rows, None, Some("VIEWS"), Some(1));
        assert_eq!(
            (in_section.total_matches, in_section.shortcuts.len()),
            (2, 1)
        );
        assert!(in_section.has_more());
        assert_eq!(
            search(&rows, Some("zzz"), None, None).format_human(),
            "No shortcut matched."
        );
    }

    #[test]
    fn empty_normalized_query_matches_every_row() {
        let rows = load_shortcuts(SAMPLE);
        assert_eq!(search(&rows, Some("é"), None, None).total_matches, 3);
        assert_eq!(search(&rows, Some("ß"), None, None).total_matches, 0);
    }
}
