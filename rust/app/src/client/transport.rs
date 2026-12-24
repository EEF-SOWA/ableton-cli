//! TCP JSONL, recording, and replay transports, as in `src/ableton_cli/client/transport.py`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode};
use crate::output;

pub const SOCKET_GRACE_MS: i64 = 2000;

pub fn socket_timeout_ms(request_timeout_ms: i64) -> i64 {
    request_timeout_ms.saturating_add(SOCKET_GRACE_MS)
}

pub trait JsonTransport {
    fn send(&mut self, payload: &Map<String, Value>) -> Result<Map<String, Value>, AppError>;
    #[allow(dead_code)]
    fn close(&mut self);
}

pub struct TcpJsonlTransport {
    host: String,
    port: u16,
    request_timeout: Duration,
    socket_timeout: Duration,
    reader: Option<BufReader<TcpStream>>,
}

impl TcpJsonlTransport {
    pub fn new(host: String, port: i64, timeout_ms: i64) -> Self {
        let port = u16::try_from(port).unwrap_or(0);
        let request_ms = u64::try_from(timeout_ms.max(1)).unwrap_or(1);
        let socket_ms = u64::try_from(socket_timeout_ms(timeout_ms).max(1)).unwrap_or(1);
        Self {
            host,
            port,
            request_timeout: Duration::from_millis(request_ms),
            socket_timeout: Duration::from_millis(socket_ms),
            reader: None,
        }
    }

    fn ensure_connection(&mut self) -> Result<(), AppError> {
        if self.reader.is_some() {
            return Ok(());
        }

        let addrs: Vec<_> = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|_| {
                AppError::ableton_not_reachable(
                    format!(
                        "Network error while connecting to {}:{}",
                        self.host, self.port
                    ),
                    "Check host/port and confirm the Remote Script is running.",
                )
            })?
            .collect();

        if addrs.is_empty() {
            return Err(AppError::ableton_not_reachable(
                format!(
                    "Network error while connecting to {}:{}",
                    self.host, self.port
                ),
                "Check host/port and confirm the Remote Script is running.",
            ));
        }

        let mut last_err: Option<std::io::Error> = None;
        let mut connected: Option<TcpStream> = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, self.request_timeout) {
                Ok(stream) => {
                    connected = Some(stream);
                    break;
                }
                Err(err) => last_err = Some(err),
            }
        }

        let stream = match connected {
            Some(stream) => stream,
            None => {
                let err = last_err.expect("at least one connect attempt failed");
                return Err(match err.kind() {
                    ErrorKind::TimedOut | ErrorKind::WouldBlock => AppError::timeout(
                        format!(
                            "Timed out while communicating with {}:{}",
                            self.host, self.port
                        ),
                        "Increase --timeout-ms or verify Ableton Remote Script responsiveness.",
                    ),
                    ErrorKind::ConnectionRefused => AppError::ableton_not_reachable(
                        format!("Unable to connect to {}:{}", self.host, self.port),
                        "Start Ableton Live and enable the Remote Script.",
                    ),
                    _ => AppError::ableton_not_reachable(
                        format!(
                            "Network error while connecting to {}:{}",
                            self.host, self.port
                        ),
                        "Check host/port and confirm the Remote Script is running.",
                    ),
                });
            }
        };

        let _ = stream.set_read_timeout(Some(self.socket_timeout));
        let _ = stream.set_write_timeout(Some(self.socket_timeout));
        self.reader = Some(BufReader::new(stream));
        Ok(())
    }
}

impl JsonTransport for TcpJsonlTransport {
    fn close(&mut self) {
        self.reader = None;
    }

    fn send(&mut self, payload: &Map<String, Value>) -> Result<Map<String, Value>, AppError> {
        let mut serialized = serde_json::to_string(&Value::Object(payload.clone()))
            .expect("JSON object always serializes");
        serialized.push('\n');

        self.ensure_connection()?;
        let mut raw = Vec::new();
        let io_result = {
            let reader = self.reader.as_mut().expect("connection established");
            let write_res = reader
                .get_mut()
                .write_all(serialized.as_bytes())
                .and_then(|()| reader.get_mut().flush());
            match write_res {
                Ok(()) => reader.read_until(b'\n', &mut raw).map(|_| ()),
                Err(err) => Err(err),
            }
        };

        if let Err(err) = io_result {
            self.close();
            return Err(match err.kind() {
                ErrorKind::TimedOut | ErrorKind::WouldBlock => AppError::timeout(
                    format!(
                        "Timed out while communicating with {}:{}",
                        self.host, self.port
                    ),
                    "Increase --timeout-ms or verify Ableton Remote Script responsiveness.",
                ),
                _ => AppError::ableton_not_reachable(
                    format!(
                        "Network error while communicating with {}:{}",
                        self.host, self.port
                    ),
                    "Check host/port and confirm the Remote Script is running.",
                ),
            });
        }

        if raw.is_empty() {
            self.close();
            return Err(AppError::protocol_error(
                "PROTOCOL_CONNECTION_CLOSED",
                "Remote endpoint closed connection without response",
                "Ensure the Remote Script returns one JSON line per request.",
            ));
        }

        // After a bad or cut-off line the stream may be out of step, so the next request reconnects.
        let decoded = serde_json::from_slice::<Value>(&raw);
        if !raw.ends_with(b"\n") || !matches!(decoded, Ok(Value::Object(_))) {
            self.close();
        }

        match decoded {
            Ok(Value::Object(map)) => Ok(map),
            Ok(_) => Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Response must be a JSON object",
                "Return object payloads from Remote Script.",
            )),
            Err(_) => Err(AppError::protocol_error(
                "PROTOCOL_MALFORMED_JSON",
                "Received malformed JSON from Remote Script",
                "Check protocol implementation in Remote Script.",
            )),
        }
    }
}

pub struct RecordingTransport {
    inner: Box<dyn JsonTransport>,
    path: PathBuf,
}

impl RecordingTransport {
    pub fn new(inner: Box<dyn JsonTransport>, path: PathBuf) -> Self {
        Self { inner, path }
    }

    fn append_entry(&self, entry: &Value) -> Result<(), AppError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                AppError::with_code(
                    "INTERNAL_ERROR",
                    format!("Failed to create record directory: {e}"),
                    None,
                    ExitCode::InternalError,
                    None,
                )
            })?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| {
                AppError::with_code(
                    "INTERNAL_ERROR",
                    format!("Failed to open record file: {e}"),
                    None,
                    ExitCode::InternalError,
                    None,
                )
            })?;
        let line = serde_json::to_string(entry).expect("JSON value always serializes");
        writeln!(file, "{line}").map_err(|e| {
            AppError::with_code(
                "INTERNAL_ERROR",
                format!("Failed to write record file: {e}"),
                None,
                ExitCode::InternalError,
                None,
            )
        })
    }

    fn recorded_request(payload: &Map<String, Value>) -> Value {
        let mut cloned = payload.clone();
        if let Some(Value::Object(meta)) = cloned.get_mut("meta")
            && meta.contains_key("auth_token")
        {
            meta.insert("auth_token".to_string(), Value::String("***".to_string()));
        }
        Value::Object(cloned)
    }
}

impl JsonTransport for RecordingTransport {
    fn close(&mut self) {
        self.inner.close();
    }

    fn send(&mut self, payload: &Map<String, Value>) -> Result<Map<String, Value>, AppError> {
        match self.inner.send(payload) {
            Ok(response) => {
                self.append_entry(&json!({
                    "request": Self::recorded_request(payload),
                    "response": Value::Object(response.clone()),
                    "error": Value::Null,
                }))?;
                Ok(response)
            }
            Err(err) => {
                let _ = self.append_entry(&json!({
                    "request": Self::recorded_request(payload),
                    "response": Value::Null,
                    "error": {
                        "error_code": err.code,
                        "message": err.message,
                        "hint": err.hint,
                        "exit_code": err.exit_code as i64,
                        "details": err.details.clone().map(|d| Value::Object(*d)).unwrap_or_else(|| json!({})),
                    },
                }));
                Err(err)
            }
        }
    }
}

pub struct ReplayTransport {
    entries_by_key: HashMap<String, VecDeque<Map<String, Value>>>,
}

impl ReplayTransport {
    pub fn from_path(path: &Path) -> Result<Self, AppError> {
        if !path.exists() {
            return Err(AppError::invalid_argument(
                format!("Replay file does not exist: {}", path.display()),
                "Provide an existing JSONL path to --replay.",
            ));
        }

        let content = fs::read_to_string(path).map_err(|e| {
            AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                format!("Failed to read replay file: {e}"),
                "Provide a readable UTF-8 JSONL path to --replay.",
            )
        })?;

        let mut entries_by_key: HashMap<String, VecDeque<Map<String, Value>>> = HashMap::new();
        for (idx, raw_line) in content.lines().enumerate() {
            let line_number = idx + 1;
            if raw_line.trim().is_empty() {
                continue;
            }
            let entry: Value = serde_json::from_str(raw_line).map_err(|_| {
                AppError::protocol_error(
                    "PROTOCOL_INVALID_RESPONSE",
                    format!("Replay file line {line_number} is not valid JSON"),
                    "Fix JSONL formatting in replay file.",
                )
            })?;
            let Value::Object(entry_map) = entry else {
                return Err(AppError::protocol_error(
                    "PROTOCOL_INVALID_RESPONSE",
                    format!("Replay file line {line_number} must be an object"),
                    "Use object-per-line JSONL format.",
                ));
            };
            let Some(Value::Object(request)) = entry_map.get("request") else {
                return Err(AppError::protocol_error(
                    "PROTOCOL_INVALID_RESPONSE",
                    format!("Replay file line {line_number}.request must be an object"),
                    "Each replay entry requires a request object.",
                ));
            };
            let key = Self::request_key(request)?;
            entries_by_key.entry(key).or_default().push_back(entry_map);
        }

        Ok(Self { entries_by_key })
    }

    fn request_key(request: &Map<String, Value>) -> Result<String, AppError> {
        let Some(Value::String(name)) = request.get("name") else {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay request.name must be a non-empty string",
                "Record new replay fixtures with --record.",
            ));
        };
        if name.is_empty() {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay request.name must be a non-empty string",
                "Record new replay fixtures with --record.",
            ));
        }
        let args = match request.get("args") {
            None => Value::Object(Map::new()),
            Some(Value::Object(map)) => Value::Object(map.clone()),
            Some(_) => {
                return Err(AppError::protocol_error(
                    "PROTOCOL_INVALID_RESPONSE",
                    "Replay request.args must be an object",
                    "Record new replay fixtures with --record.",
                ));
            }
        };
        let normalized = json!({"args": args, "name": name});
        Ok(canonical_sorted_json(&normalized))
    }

    fn replay_error(payload: &Value) -> AppError {
        let Some(map) = payload.as_object() else {
            return AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay error payload must be an object",
                "Record new replay fixtures with --record.",
            );
        };
        let code_value = map.get("error_code").or_else(|| map.get("code"));
        let Some(Value::String(code)) = code_value else {
            return AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay error payload is missing error_code",
                "Record new replay fixtures with --record.",
            );
        };
        if code.is_empty() {
            return AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay error payload is missing error_code",
                "Record new replay fixtures with --record.",
            );
        }
        let Some(Value::String(message)) = map.get("message") else {
            return AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay error payload is missing message",
                "Record new replay fixtures with --record.",
            );
        };
        if message.is_empty() {
            return AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay error payload is missing message",
                "Record new replay fixtures with --record.",
            );
        }
        let hint = match map.get("hint") {
            None | Some(Value::Null) => None,
            Some(Value::String(h)) => Some(h.clone()),
            Some(_) => {
                return AppError::protocol_error(
                    "PROTOCOL_INVALID_RESPONSE",
                    "Replay error payload hint must be a string or null",
                    "Record new replay fixtures with --record.",
                );
            }
        };
        let raw_exit = map.get("exit_code").and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
        });
        let Some(exit_code) = raw_exit.and_then(ExitCode::from_i64) else {
            return AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay error payload exit_code is invalid",
                "Record new replay fixtures with --record.",
            );
        };
        let details = match map.get("details") {
            None | Some(Value::Null) => None,
            Some(Value::Object(d)) => Some(d.clone()),
            Some(_) => {
                return AppError::protocol_error(
                    "PROTOCOL_INVALID_RESPONSE",
                    "Replay error payload details must be an object or null",
                    "Record new replay fixtures with --record.",
                );
            }
        };
        AppError::with_code(code.clone(), message.clone(), hint, exit_code, details)
    }
}

impl JsonTransport for ReplayTransport {
    fn close(&mut self) {}

    fn send(&mut self, payload: &Map<String, Value>) -> Result<Map<String, Value>, AppError> {
        let key = Self::request_key(payload)?;
        let Some(bucket) = self.entries_by_key.get_mut(&key) else {
            return Err(AppError::with_code(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay fixture does not contain a matching request",
                Some("Record fixtures with --record for the exact name+args sequence.".to_string()),
                ExitCode::ProtocolMismatch,
                Some(output::object(json!({
                    "name": payload.get("name").cloned().unwrap_or(Value::Null),
                    "args": payload.get("args").cloned().unwrap_or(Value::Null),
                }))),
            ));
        };
        let Some(entry) = bucket.pop_front() else {
            return Err(AppError::with_code(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay fixture does not contain a matching request",
                Some("Record fixtures with --record for the exact name+args sequence.".to_string()),
                ExitCode::ProtocolMismatch,
                Some(output::object(json!({
                    "name": payload.get("name").cloned().unwrap_or(Value::Null),
                    "args": payload.get("args").cloned().unwrap_or(Value::Null),
                }))),
            ));
        };

        if let Some(replay_err) = entry.get("error")
            && !replay_err.is_null()
        {
            return Err(Self::replay_error(replay_err));
        }

        let Some(Value::Object(response)) = entry.get("response") else {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Replay entry response must be an object",
                "Record new replay fixtures with --record.",
            ));
        };
        let mut replayed = response.clone();
        if let Some(request_id) = payload.get("request_id") {
            replayed.insert("request_id".to_string(), request_id.clone());
        }
        Ok(replayed)
    }
}

fn sort_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, Value> =
                map.iter().map(|(k, v)| (k, sort_value(v))).collect();
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sort_value).collect()),
        other => other.clone(),
    }
}

fn canonical_sorted_json(value: &Value) -> String {
    serde_json::to_string(&sort_value(value)).expect("JSON value always serializes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn tcp_transport_roundtrips_with_local_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            let resp = json!({
                "ok": true,
                "request_id": req["request_id"],
                "protocol_version": 3,
                "result": {"pong": true},
                "error": null
            });
            let mut out = serde_json::to_string(&resp).unwrap();
            out.push('\n');
            reader.get_mut().write_all(out.as_bytes()).unwrap();
            reader.get_mut().flush().unwrap();
        });

        let mut transport = TcpJsonlTransport::new("127.0.0.1".to_string(), i64::from(port), 1000);
        let req = output::object(json!({"name": "ping", "request_id": "abc"}));
        let resp = transport.send(&req).unwrap();
        assert_eq!(resp["ok"], json!(true));
        assert_eq!(resp["result"]["pong"], json!(true));
        server.join().unwrap();
    }

    #[test]
    fn tcp_transport_reconnects_after_a_bad_or_cut_off_line() {
        for (reply, code) in [
            (&b"not json\n"[..], Some("PROTOCOL_MALFORMED_JSON")),
            (b"\xff\n", Some("PROTOCOL_MALFORMED_JSON")),
            (b"[1]\n", Some("PROTOCOL_INVALID_RESPONSE")),
            (b"{\"ok\": true}", None),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = i64::from(listener.local_addr().unwrap().port());
            let server = thread::spawn(move || {
                for reply in [reply, b"{\"ok\": true}\n"] {
                    let (stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(stream);
                    reader.read_line(&mut String::new()).unwrap();
                    reader.get_mut().write_all(reply).unwrap();
                }
            });
            let mut transport = TcpJsonlTransport::new("127.0.0.1".to_string(), port, 1000);
            let req = output::object(json!({"name": "ping"}));
            let first = transport.send(&req).err();
            assert_eq!(first.as_ref().map(|e| e.code.as_ref()), code);
            assert!(transport.reader.is_none());
            assert_eq!(transport.send(&req).unwrap()["ok"], json!(true));
            assert!(transport.reader.is_some());
            server.join().unwrap();
        }
    }

    #[test]
    fn tcp_transport_reports_connection_refused() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let mut transport = TcpJsonlTransport::new("127.0.0.1".to_string(), i64::from(port), 200);
        let req = output::object(json!({"name": "ping", "request_id": "abc"}));
        let err = transport.send(&req).unwrap_err();
        assert_eq!(err.code, "ABLETON_NOT_REACHABLE");
        assert_eq!(err.exit_code, ExitCode::AbletonNotConnected);
        assert_eq!(
            err.message,
            format!("Unable to connect to 127.0.0.1:{port}")
        );
    }
}
