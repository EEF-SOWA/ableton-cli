# audio-analysis-rs

Pure Rust transient onset detection. `rust/app` calls `port::onset_candidates`
(`rust/app/src/audio_engine/transient.rs`).

`cases.jsonl` holds 432 cases recorded from the original Python implementation before it was
removed. `cargo test` replays every case (`tests/recorded_cases.rs`).
