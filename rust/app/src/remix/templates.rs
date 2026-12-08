//! Remix arrangement section templates, as in `src/ableton_cli/remix/templates.py`.

use serde_json::{Value, json};

use crate::errors::Stop;
use crate::pystr::{self, IntParse};

use super::manifest::remix_error;

const TEMPLATE_NAMES: [&str; 3] = ["anime-club", "anime-dnb", "anime-future-bass"];

fn template_entries(style: &str) -> Option<&'static [(&'static str, i64)]> {
    match style {
        "anime-club" => Some(&[
            ("intro", 8),
            ("verse_chop", 16),
            ("build", 16),
            ("chorus_drop", 32),
            ("breakdown", 16),
            ("final_drop", 32),
            ("outro", 8),
        ]),
        "anime-dnb" => Some(&[
            ("intro", 16),
            ("pre_drop_vocal", 8),
            ("drop", 32),
            ("bridge", 16),
            ("second_drop", 32),
        ]),
        "anime-future-bass" => Some(&[
            ("intro_pad", 8),
            ("vocal_verse", 16),
            ("build", 8),
            ("supersaw_drop", 32),
        ]),
        _ => None,
    }
}

pub fn template_sections(style: &str, bars: Option<&str>) -> Result<Vec<Value>, Stop> {
    if let Some(bars_spec) = bars {
        return parse_bars(bars_spec);
    }
    let key = pystr::strip(style);
    let Some(entries) = template_entries(key) else {
        return Err(remix_error(
            format!("unknown remix template: {style}"),
            format!("Use one of: {}.", TEMPLATE_NAMES.join(", ")),
        )
        .into());
    };
    let mut start_bar = 1;
    let mut sections = Vec::with_capacity(entries.len());
    for &(name, length) in entries {
        let end_bar = start_bar + length - 1;
        sections.push(json!({
            "name": name,
            "start_bar": start_bar,
            "end_bar": end_bar,
        }));
        start_bar = end_bar + 1;
    }
    Ok(sections)
}

fn parse_bars(bars: &str) -> Result<Vec<Value>, Stop> {
    let mut start_bar = 1;
    let mut sections = Vec::new();
    for raw in bars.split(',') {
        let (name, length_raw) = match raw.split_once(':') {
            Some((n, l)) => (n, l),
            None => (raw, ""),
        };
        let trimmed_name = pystr::strip(name);
        if trimmed_name.is_empty() || pystr::strip(length_raw).is_empty() {
            return Err(remix_error(
                format!("invalid bars spec: {}", pystr::repr_str(raw)),
                "Use bars like intro:8,build:16,drop:32.",
            )
            .into());
        }
        let length = match pystr::parse_int(length_raw) {
            IntParse::Value(v) => v,
            IntParse::Invalid => {
                return Err(remix_error(
                    format!("bar length must be an integer: {}", pystr::repr_str(raw)),
                    "Use bars like intro:8.",
                )
                .into());
            }
            IntParse::Unsupported => return Err(Stop::Fallback),
        };
        if length <= 0 {
            return Err(remix_error(
                format!("bar length must be > 0: {}", pystr::repr_str(raw)),
                "Use positive bar counts.",
            )
            .into());
        }
        let end_bar = start_bar + length - 1;
        sections.push(json!({
            "name": trimmed_name,
            "start_bar": start_bar,
            "end_bar": end_bar,
        }));
        start_bar = end_bar + 1;
    }
    if sections.is_empty() {
        return Err(remix_error("bars must not be empty", "Use bars like intro:8,drop:32.").into());
    }
    Ok(sections)
}
