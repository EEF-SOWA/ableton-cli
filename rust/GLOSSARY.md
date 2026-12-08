# Glossary — ableton-cli Python to Rust Mapping

| Python Domain Term | Source Location | Meaning | Rust Name (Module / Type) |
|---|---|---|---|
| `AppError` | `src/ableton_cli/errors.py` | Structured domain error with `error_code`, `message`, `hint`, `exit_code`, `details` | `rust/app` `errors::AppError` |
| `ErrorCode` | `src/ableton_cli/errors.py` | Machine-readable error code string (`INVALID_ARGUMENT`, `CONFIG_INVALID`, etc.) | `AppError::code` (`&'static str`) |
| `ExitCode` | `src/ableton_cli/errors.py` | Fixed CLI exit codes (`0, 2, 3, 10, 11, 12, 13, 20, 99`) | `errors::ExitCode` (variants added as routes need them) |
| JSON envelope | `src/ableton_cli/output.py` | `{ok, command, args, result, error}` emitted under `--output json` | `output::success_payload` / `output::error_payload` |
| Fallback signal | (Rust only) | A route stops because the original must run the whole command, or because it reports an error | `errors::Stop::{Fallback, Error}` |
| `Settings` | `src/ableton_cli/config.py` | Merged defaults + `config.toml` + `ABLETON_CLI_*` env + CLI flags | `config::Settings` |
| `AbletonClient` / JSONL v3 | `src/ableton_cli/client/` | Local TCP JSONL client to `127.0.0.1:<port>` speaking protocol v3 | `ableton_client::Client` |
| `LiveSetDocument` | `src/ableton_cli/liveset/document.py` | Loaded `.als` (gzip-compressed XML) document with version and root node | `ableton_liveset::LiveSetDocument` |
| `Finding` | `src/ableton_cli/liveset/findings.py` | Lint/integrity/media diagnostic `{code, severity, message, details}` | `ableton_liveset::Finding` |
| `AutomationScope` | `src/ableton_cli/liveset/ops/automation.py` | Target track/return/master selector for offline `.als` mutations | `ableton_liveset::ops::AutomationScope` |
| `onset_candidates` | `src/ableton_cli/audio_analysis/transient.py` | Transient peak detector (already ported in `rust/audio-analysis-rs`) | `audio_analysis_rs::port::onset_candidates` |
| Remote Script | `remote_script/AbletonCliRemote/` | Python 3.11 script running inside Ableton Live (kept in Python, bundled as assets) | Bundled static assets (`include_dir`) |
