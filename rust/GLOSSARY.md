# Glossary — ableton-cli Python to Rust Mapping

| Python Domain Term | Source Location | Meaning | Rust Name (Module / Type) |
|---|---|---|---|
| `AppError` | `rust/app/src/errors.rs` | Structured domain error with `error_code`, `message`, `hint`, `exit_code`, `details` | `rust/app` `errors::AppError` |
| `ErrorCode` | `rust/app/src/errors.rs` | Machine-readable error code string (`INVALID_ARGUMENT`, `CONFIG_INVALID`, etc.) | `AppError::code` (`&'static str`) |
| `ExitCode` | `rust/app/src/errors.rs` | Fixed CLI exit codes (`0, 2, 3, 10, 11, 12, 13, 20, 99`) | `errors::ExitCode` (variants added as routes need them) |
| JSON envelope | `rust/app/src/output.rs` | `{ok, command, args, result, error}` emitted under `--output json` | `output::success_payload` / `output::error_payload` |
| Fallback signal | (Rust only) | A route stops because the original must run the whole command, or because it reports an error | `errors::Stop::{Fallback, Error}` |
| `Settings` | `rust/app/src/config.rs` | Merged defaults + `config.toml` + `ABLETON_CLI_*` env + CLI flags | `config::Settings` |
| `AbletonClient` / JSONL v3 | `rust/app/src/client/` | Local TCP JSONL client to `127.0.0.1:<port>` speaking protocol v3 | `client::AbletonClient` |
| `LiveSetDocument` | `rust/app/src/liveset/document.rs` | Loaded `.als` (gzip-compressed XML) document with version and root node | `liveset::document::LiveSetDocument` |
| `Finding` | `rust/app/src/liveset/findings.rs` | Lint/integrity/media diagnostic `{code, severity, message, details}` | `liveset::findings::Finding` |
| `AutomationScope` | `rust/app/src/liveset/ops/automation.rs` | Target track/return/master selector for offline `.als` mutations | `liveset::ops::automation::AutomationScope` |
| `onset_candidates` | `rust/app/src/audio_engine/transient.rs` | Transient peak detector (already ported in `rust/audio-analysis-rs`) | `audio_analysis_rs::port::onset_candidates` |
| Remote Script | `remote_script/AbletonCliRemote/` | Python 3.11 script running inside Ableton Live (kept in Python, bundled as assets) | `assets::remote_script_files` (`build.rs` embeds the files with `include_bytes!`) |
