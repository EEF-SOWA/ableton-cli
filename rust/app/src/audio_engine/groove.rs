//! Beat grid parsing and groove extraction, matching `beat_grid.py` and
//! `audio_analysis/groove.py`.

use serde_json::{Map, Value, json};

use crate::pystr;

use super::transient::round_digits;

pub const BEATS_PER_BAR: f64 = 4.0;
const BEATS_PER_WHOLE_NOTE: f64 = 4.0;
const TRIPLET_FACTOR: f64 = 2.0 / 3.0;

pub fn parse_grid_to_beats(grid: &str) -> Result<f64, String> {
    let text = pystr::strip(grid);
    let upper = text.to_ascii_uppercase();
    let triplet = upper.ends_with('T');
    let core = if triplet {
        &text[..text.len() - 1]
    } else {
        text
    };

    let parts: Vec<&str> = core.split('/').collect();
    if parts.len() != 2 {
        return Err(format!("Invalid grid value: {}", pystr::repr_str(grid)));
    }

    let numerator: f64 = parts[0]
        .trim()
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
        .ok_or_else(|| format!("Invalid grid value: {}", pystr::repr_str(grid)))?;
    let denominator: f64 = parts[1]
        .trim()
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
        .ok_or_else(|| format!("Invalid grid value: {}", pystr::repr_str(grid)))?;

    if numerator <= 0.0 || denominator <= 0.0 {
        return Err(format!("Invalid grid value: {}", pystr::repr_str(grid)));
    }

    let mut beats = (numerator / denominator) * BEATS_PER_WHOLE_NOTE;
    if triplet {
        beats *= TRIPLET_FACTOR;
    }
    Ok(beats)
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    }
}

pub fn extract_groove(
    transients: &[(f64, f64)],
    grid: &str,
    beats_per_bar: f64,
    round_to: u32,
) -> Result<Map<String, Value>, String> {
    let grid_beats = parse_grid_to_beats(grid)?;
    if beats_per_bar <= 0.0 {
        return Err("beats_per_bar must be > 0".to_string());
    }
    let slots_per_bar_f = (beats_per_bar / grid_beats).round_ties_even();
    if slots_per_bar_f < 1.0 {
        return Err("grid must divide beats_per_bar into at least one slot".to_string());
    }
    let slots_per_bar = slots_per_bar_f as usize;
    if (slots_per_bar as f64 * grid_beats - beats_per_bar).abs() > 1e-9 {
        return Err(format!(
            "grid {} does not divide {} beats evenly",
            pystr::repr_str(grid),
            format_compact_float(beats_per_bar)
        ));
    }

    let mut offsets_by_slot: Vec<Vec<f64>> = vec![Vec::new(); slots_per_bar];
    let mut velocities_by_slot: Vec<Vec<f64>> = vec![Vec::new(); slots_per_bar];

    for &(position, strength) in transients {
        if position < 0.0 {
            return Err(format!(
                "transient position must be >= 0, got {}",
                pystr::format_py_float(position)
            ));
        }
        let absolute_slot = (position / grid_beats).round_ties_even() as usize;
        let within_bar_slot = absolute_slot % slots_per_bar;
        let timing_offset = position - (absolute_slot as f64 * grid_beats);
        offsets_by_slot[within_bar_slot].push(timing_offset);
        velocities_by_slot[within_bar_slot].push(strength);
    }

    let mut slots = Vec::with_capacity(slots_per_bar);
    for index in 0..slots_per_bar {
        let offsets = &offsets_by_slot[index];
        let velocities = &velocities_by_slot[index];
        let timing_offset = if offsets.is_empty() {
            0.0
        } else {
            round_digits(median(offsets), round_to)
        };
        let velocity_scale = if velocities.is_empty() {
            1.0
        } else {
            round_digits(median(velocities), round_to)
        };
        slots.push(json!({
            "position": round_digits(index as f64 * grid_beats, round_to),
            "timing_offset": timing_offset,
            "velocity_scale": velocity_scale,
        }));
    }

    let mut profile = Map::new();
    profile.insert("grid".into(), json!(grid));
    profile.insert("slots".into(), Value::Array(slots));
    Ok(profile)
}

fn format_compact_float(value: f64) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_grids_and_rejects_invalid() {
        assert!((parse_grid_to_beats("1/4").unwrap() - 1.0).abs() < 1e-12);
        assert!((parse_grid_to_beats("1/16").unwrap() - 0.25).abs() < 1e-12);
        assert!((parse_grid_to_beats("1/8T").unwrap() - (0.5 * 2.0 / 3.0)).abs() < 1e-12);
        assert!((parse_grid_to_beats("1/16t").unwrap() - (0.25 * 2.0 / 3.0)).abs() < 1e-12);
        for bad in ["", "1", "1/0", "0/4", "-1/4", "a/b", "1/4/8"] {
            assert!(parse_grid_to_beats(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn extracts_swing_and_median_velocity() {
        let grid_beats = parse_grid_to_beats("1/16").unwrap();
        let delta = 0.03;
        let mut transients = Vec::new();
        for bar in 0..4 {
            for slot in 0..16 {
                let mut pos = f64::from(bar) * 4.0 + f64::from(slot) * grid_beats;
                if slot % 2 == 1 {
                    pos += delta;
                }
                transients.push((pos, 1.0));
            }
        }
        let profile = extract_groove(&transients, "1/16", BEATS_PER_BAR, 6).unwrap();
        let slots = profile["slots"].as_array().unwrap();
        assert_eq!(slots.len(), 16);
        assert!((slots[1]["timing_offset"].as_f64().unwrap() - delta).abs() < 1e-6);
        assert_eq!(slots[0]["timing_offset"].as_f64().unwrap(), 0.0);

        let vel_profile = extract_groove(
            &[(0.0, 0.2), (4.0, 0.4), (8.0, 0.9), (grid_beats, 1.0)],
            "1/16",
            BEATS_PER_BAR,
            6,
        )
        .unwrap();
        assert_eq!(
            vel_profile["slots"][0]["velocity_scale"].as_f64().unwrap(),
            0.4
        );
        assert_eq!(
            vel_profile["slots"][2]["velocity_scale"].as_f64().unwrap(),
            1.0
        );
    }
}
