//! Polling helpers for `session watch` (`watch.py`).

use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::client::AbletonClient;
use crate::errors::{AppError, Stop};
use crate::output;
use crate::pystr;
use crate::remote::call;
use crate::session_cmds::compute_session_diff;

pub const WATCH_SCOPES: [&str; 4] = ["song", "tracks", "transport", "all"];
const VOLATILE_SONG_INFO_KEYS: [&str; 2] = ["current_time", "beat_position"];

pub trait SnapshotSource {
    fn session_snapshot(&mut self) -> Result<Map<String, Value>, Stop>;
}

impl SnapshotSource for AbletonClient {
    fn session_snapshot(&mut self) -> Result<Map<String, Value>, Stop> {
        call(self, "session_snapshot", json!({}))
    }
}

pub fn validate_watch_interval(interval_ms: i64) -> Result<(), Stop> {
    if interval_ms < 50 {
        return Err(AppError::invalid_argument(
            format!("interval_ms must be >= 50, got {interval_ms}"),
            "Use --interval-ms >= 50.",
        )
        .into());
    }
    Ok(())
}

pub fn validate_watch_scope(scope: &str) -> Result<(), Stop> {
    if !WATCH_SCOPES.contains(&scope) {
        return Err(AppError::invalid_argument(
            format!(
                "scope must be one of ['all', 'song', 'tracks', 'transport'], got {}",
                pystr::repr_str(scope)
            ),
            "Use --scope song|tracks|transport|all.",
        )
        .into());
    }
    Ok(())
}

fn scope_keys(scope: &str) -> Option<&'static [&'static str]> {
    match scope {
        "song" | "transport" => Some(&["song_info"]),
        "tracks" => Some(&["tracks_list"]),
        "all" => Some(&["song_info", "session_info", "tracks_list", "scenes_list"]),
        _ => None,
    }
}

pub fn build_watch_snapshot(
    source: &mut impl SnapshotSource,
    scope: &str,
) -> Result<Map<String, Value>, Stop> {
    let keys = scope_keys(scope).ok_or(Stop::Fallback)?;
    let full = source.session_snapshot()?;
    let mut selected = Map::new();
    for &key in keys {
        if let Some(value) = full.get(key) {
            selected.insert(key.to_string(), value.clone());
        }
    }
    Ok(selected)
}

pub fn strip_volatile(
    mut snapshot: Map<String, Value>,
    include_position: bool,
) -> Map<String, Value> {
    if include_position {
        return snapshot;
    }
    if let Some(Value::Object(song_info)) = snapshot.get_mut("song_info") {
        for key in VOLATILE_SONG_INFO_KEYS {
            song_info.remove(key);
        }
    }
    snapshot
}

fn has_non_empty_map(value: &Value) -> bool {
    value.as_object().is_some_and(|map| !map.is_empty())
}

#[allow(clippy::too_many_arguments)]
pub fn run_watch_loop_with(
    source: &mut impl SnapshotSource,
    scope: &str,
    interval: Duration,
    count: Option<i64>,
    include_position: bool,
    mut emit: impl FnMut(&Value),
    mut sleep_fn: impl FnMut(Duration) -> Result<(), Stop>,
    mut time_fn: impl FnMut() -> f64,
) -> Result<(), Stop> {
    let mut previous = strip_volatile(build_watch_snapshot(source, scope)?, include_position);
    let mut emitted: i64 = 0;
    while count.is_none_or(|limit| emitted < limit) {
        sleep_fn(interval)?;
        let current = strip_volatile(build_watch_snapshot(source, scope)?, include_position);
        let (added, removed, changed) = compute_session_diff(&previous, &current)?;
        if has_non_empty_map(&added) || has_non_empty_map(&removed) || has_non_empty_map(&changed) {
            let payload = json!({
                "ts": time_fn(),
                "diff": {
                    "added": added,
                    "removed": removed,
                    "changed": changed,
                },
            });
            emit(&payload);
            emitted += 1;
        }
        previous = current;
    }
    Ok(())
}

pub fn run_watch_loop(
    source: &mut impl SnapshotSource,
    scope: &str,
    interval_ms: i64,
    count: Option<i64>,
    include_position: bool,
) -> Result<(), Stop> {
    let interval = Duration::from_millis(u64::try_from(interval_ms).unwrap_or(50));
    run_watch_loop_with(
        source,
        scope,
        interval,
        count,
        include_position,
        |payload| crate::output::outln!("{}", output::dumps(payload)),
        |duration| {
            thread::sleep(duration);
            Ok(())
        },
        || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct FakeSnapshots {
        items: VecDeque<Map<String, Value>>,
        last: Map<String, Value>,
    }

    impl FakeSnapshots {
        fn new(snapshots: Vec<Value>) -> Self {
            let mut items: VecDeque<Map<String, Value>> =
                snapshots.into_iter().map(output::object).collect();
            let last = items.back().cloned().unwrap_or_default();
            if items.is_empty() {
                items.push_back(last.clone());
            }
            Self { items, last }
        }
    }

    impl SnapshotSource for FakeSnapshots {
        fn session_snapshot(&mut self) -> Result<Map<String, Value>, Stop> {
            Ok(self.items.pop_front().unwrap_or_else(|| self.last.clone()))
        }
    }

    fn full_snapshot(tempo: f64, current_time: f64) -> Value {
        json!({
            "song_info": {
                "tempo": tempo,
                "is_playing": true,
                "current_time": current_time,
                "beat_position": current_time,
            },
            "session_info": {"track_count": 2},
            "tracks_list": {"tracks": [{"index": 0, "name": "Track 1"}]},
            "scenes_list": {"scenes": [{"index": 0, "name": "Intro"}]},
        })
    }

    #[test]
    fn scope_selection_and_volatile_stripping_match_python() {
        let mut src = FakeSnapshots::new(vec![full_snapshot(120.0, 4.0)]);
        let song = build_watch_snapshot(&mut src, "song").ok().unwrap();
        assert_eq!(song.keys().collect::<Vec<_>>(), vec!["song_info"]);

        let stripped = strip_volatile(song.clone(), false);
        let song_info = stripped["song_info"].as_object().unwrap();
        assert!(!song_info.contains_key("current_time"));
        assert!(!song_info.contains_key("beat_position"));
        assert_eq!(song_info["tempo"], json!(120.0));

        let kept = strip_volatile(song, true);
        assert!(
            kept["song_info"]
                .as_object()
                .unwrap()
                .contains_key("current_time")
        );
    }

    #[test]
    fn watch_loop_skips_equal_and_volatile_changes_unless_included() {
        let mut src = FakeSnapshots::new(vec![
            full_snapshot(120.0, 0.0),
            full_snapshot(120.0, 4.0),
            full_snapshot(125.0, 8.0),
        ]);
        let mut emitted = Vec::new();
        let mut sleeps = 0;
        run_watch_loop_with(
            &mut src,
            "transport",
            Duration::from_millis(500),
            Some(1),
            false,
            |p| emitted.push(p.clone()),
            |_| {
                sleeps += 1;
                Ok(())
            },
            || 42.0,
        )
        .ok()
        .unwrap();

        assert_eq!(sleeps, 2);
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0]["ts"], json!(42.0));
        assert_eq!(
            emitted[0]["diff"]["changed"]["song_info"]["tempo"],
            json!({"from": 120.0, "to": 125.0})
        );
    }

    #[test]
    fn watch_validators_reject_low_interval_and_unknown_scope() {
        assert!(matches!(
            validate_watch_interval(10),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT" && e.message == "interval_ms must be >= 50, got 10"
        ));
        assert!(matches!(
            validate_watch_scope("bogus"),
            Err(Stop::Error(e)) if e.code == "INVALID_ARGUMENT" && e.message == "scope must be one of ['all', 'song', 'tracks', 'transport'], got 'bogus'"
        ));
    }
}
