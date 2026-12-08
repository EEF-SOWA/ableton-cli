//! NDJSON event subscription client (`client/events.py`).

use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::config::Settings;
use crate::errors::{AppError, Stop};
use crate::pystr;
use crate::remote::py_truthy;

pub const KNOWN_EVENTS: [&str; 4] = ["tempo", "is_playing", "playing_position", "selected_track"];
const EVENT_LINE_KEYS: [&str; 6] = ["type", "protocol_version", "event", "ts", "data", "dropped"];

fn py_repr_opt(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(Value::String(s)) => pystr::repr_str(s),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

fn py_sorted_list_repr<'a>(items: impl Iterator<Item = &'a str>) -> String {
    // Python's `sorted(list)` keeps duplicates.
    let mut sorted: Vec<&str> = items.collect();
    sorted.sort_unstable();
    let parts: Vec<String> = sorted.into_iter().map(pystr::repr_str).collect();
    format!("[{}]", parts.join(", "))
}

fn new_request_id() -> String {
    let mut bytes = [0u8; 16];
    let filled = File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok();
    if !filled {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = u64::from(std::process::id());
        let hi = (nanos as u64) ^ (pid.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let lo = ((nanos >> 64) as u64) ^ seq.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bytes[..8].copy_from_slice(&hi.to_be_bytes());
        bytes[8..].copy_from_slice(&lo.to_be_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut hex = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn validate_events(events: Option<&str>) -> Result<Vec<String>, Stop> {
    let Some(raw) = events else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();
    let mut unknown = Vec::new();
    for item in raw.split(',') {
        let trimmed = pystr::strip(item);
        if trimmed.is_empty() {
            continue;
        }
        if !KNOWN_EVENTS.contains(&trimmed) {
            unknown.push(trimmed.to_string());
        }
        names.push(trimmed.to_string());
    }
    if !unknown.is_empty() {
        let sorted = py_sorted_list_repr(unknown.iter().map(String::as_str));
        return Err(AppError::invalid_argument(
            format!("unknown events: {sorted}"),
            &format!("Use --events with any of: {}.", KNOWN_EVENTS.join(", ")),
        )
        .into());
    }
    Ok(names)
}

pub fn parse_event_line(payload: &Value) -> Result<(), AppError> {
    let Some(map) = payload.as_object() else {
        return Err(AppError::protocol_error(
            "PROTOCOL_INVALID_RESPONSE",
            "Event line must be a JSON object",
            "Update the Remote Script event format.",
        ));
    };
    if map.get("type").and_then(Value::as_str) != Some("event") {
        return Err(AppError::protocol_error(
            "PROTOCOL_INVALID_RESPONSE",
            format!(
                "Expected an event line, got type={}",
                py_repr_opt(map.get("type"))
            ),
            "A subscribing connection only receives event lines.",
        ));
    }
    let missing: Vec<&str> = EVENT_LINE_KEYS
        .iter()
        .copied()
        .filter(|k| !map.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(AppError::protocol_error(
            "PROTOCOL_INVALID_RESPONSE",
            format!(
                "Event line is missing keys: {}",
                py_sorted_list_repr(missing.into_iter())
            ),
            "Update the Remote Script event format.",
        ));
    }
    Ok(())
}

pub struct EventStream {
    host: String,
    port: u16,
    connect_timeout: Duration,
    idle_timeout: Option<Duration>,
    protocol_version: i64,
    auth_token: Option<String>,
    events: Vec<String>,
    reader: Option<BufReader<TcpStream>>,
    pub subscribed: Vec<String>,
}

impl EventStream {
    pub fn new(
        settings: &Settings,
        events: Vec<String>,
        idle_timeout_ms: Option<i64>,
    ) -> Result<Self, Stop> {
        let port = u16::try_from(settings.port).unwrap_or(0);
        let connect_ms = u64::try_from(settings.timeout_ms.max(1)).unwrap_or(1);
        let idle_timeout = match idle_timeout_ms {
            None => None,
            Some(ms) if ms > 0 => Some(Duration::from_millis(ms as u64)),
            Some(_) => return Err(Stop::Fallback),
        };
        Ok(Self {
            host: settings.host.clone(),
            port,
            connect_timeout: Duration::from_millis(connect_ms),
            idle_timeout,
            protocol_version: settings.protocol_version,
            auth_token: settings.auth_token.clone(),
            events,
            reader: None,
            subscribed: Vec::new(),
        })
    }

    fn connect_err(&self) -> AppError {
        AppError::ableton_not_reachable(
            format!("Unable to connect to {}:{}", self.host, self.port),
            "Start Ableton Live and enable the Remote Script.",
        )
    }

    pub fn open(&mut self) -> Result<&[String], AppError> {
        let addrs: Vec<_> = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|_| self.connect_err())?
            .collect();
        if addrs.is_empty() {
            return Err(self.connect_err());
        }

        let mut connected = None;
        for addr in addrs {
            if let Ok(stream) = TcpStream::connect_timeout(&addr, self.connect_timeout) {
                connected = Some(stream);
                break;
            }
        }
        let stream = connected.ok_or_else(|| self.connect_err())?;
        let _ = stream.set_read_timeout(Some(self.connect_timeout));
        let _ = stream.set_write_timeout(Some(self.connect_timeout));
        self.reader = Some(BufReader::new(stream));

        let mut meta = Map::new();
        if let Some(ref token) = self.auth_token {
            meta.insert("auth_token".to_string(), Value::String(token.clone()));
        }
        let request = json!({
            "type": "subscribe",
            "name": "events",
            "args": { "events": self.events },
            "meta": meta,
            "request_id": new_request_id(),
            "protocol_version": self.protocol_version,
        });
        self.write_line(&request)?;

        let Some(response) = self.read_line()? else {
            return Err(AppError::protocol_error(
                "PROTOCOL_CONNECTION_CLOSED",
                "Remote endpoint closed the subscription without a response",
                "Reinstall the Remote Script with 'ableton-cli install-remote-script --yes'.",
            ));
        };
        let obj = response.as_object().ok_or_else(|| {
            AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Subscription failed without a structured error",
                "Update the Remote Script error handling.",
            )
        })?;
        if !obj.get("ok").is_some_and(py_truthy) {
            if let Some(Value::Object(err)) = obj.get("error") {
                return Err(AppError::remote_error(err));
            }
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "Subscription failed without a structured error",
                "Update the Remote Script error handling.",
            ));
        }

        self.subscribed = obj
            .get("result")
            .and_then(Value::as_object)
            .and_then(|r| r.get("subscribed"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        if let Some(ref reader) = self.reader {
            let _ = reader.get_ref().set_read_timeout(self.idle_timeout);
        }
        Ok(&self.subscribed)
    }

    pub fn stream(
        &mut self,
        count: Option<i64>,
        mut emit: impl FnMut(&Value),
    ) -> Result<(), AppError> {
        let mut emitted: i64 = 0;
        while count.is_none_or(|limit| emitted < limit) {
            let Some(payload) = self.read_line()? else {
                return Ok(());
            };
            parse_event_line(&payload)?;
            emit(&payload);
            emitted += 1;
        }
        Ok(())
    }

    pub fn close(&mut self) {
        self.reader = None;
    }

    fn write_line(&mut self, payload: &Value) -> Result<(), AppError> {
        let reader = self.reader.as_mut().expect("event stream is open");
        let mut line = serde_json::to_string(payload).expect("JSON value always serializes");
        line.push('\n');
        reader
            .get_mut()
            .write_all(line.as_bytes())
            .and_then(|()| reader.get_mut().flush())
            .map_err(|_| {
                AppError::ableton_not_reachable(
                    "Network error while reading the event stream",
                    "Check that Ableton Live is still running.",
                )
            })
    }

    fn read_line(&mut self) -> Result<Option<Value>, AppError> {
        let reader = self.reader.as_mut().expect("event stream is open");
        let mut raw = Vec::new();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => return Ok(None),
            Ok(_) => {}
            Err(err) => {
                if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) {
                    return Ok(None);
                }
                return Err(AppError::ableton_not_reachable(
                    "Network error while reading the event stream",
                    "Check that Ableton Live is still running.",
                ));
            }
        }
        let text = std::str::from_utf8(&raw).map_err(|_| {
            AppError::protocol_error(
                "PROTOCOL_MALFORMED_JSON",
                "Received malformed JSON on the event stream",
                "Check the Remote Script event serialisation.",
            )
        })?;
        let parsed: Value = serde_json::from_str(text).map_err(|_| {
            AppError::protocol_error(
                "PROTOCOL_MALFORMED_JSON",
                "Received malformed JSON on the event stream",
                "Check the Remote Script event serialisation.",
            )
        })?;
        Ok(Some(parsed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::ExitCode;
    use std::net::TcpListener;
    use std::thread;

    fn test_settings(port: u16) -> Settings {
        use crate::config::{Overrides, resolve_settings};
        resolve_settings(
            Overrides {
                host: Some("127.0.0.1".to_string()),
                port: Some(i64::from(port)),
                timeout_ms: Some(1500),
                protocol_version: Some(3),
                ..Default::default()
            },
            Some("/nonexistent-ableton-test-config.toml"),
        )
        .ok()
        .unwrap()
    }

    #[test]
    fn validate_events_accepts_known_and_rejects_unknown() {
        assert_eq!(validate_events(None).ok(), Some(vec![]));
        assert_eq!(
            validate_events(Some("tempo, is_playing")).ok(),
            Some(vec!["tempo".to_string(), "is_playing".to_string()])
        );
        match validate_events(Some("tempo, weather, alpha")) {
            Err(Stop::Error(e)) => {
                assert_eq!(e.code, "INVALID_ARGUMENT");
                assert_eq!(e.message, "unknown events: ['alpha', 'weather']");
            }
            _ => panic!("expected INVALID_ARGUMENT error"),
        }
        match validate_events(Some("weather,tempo,weather")) {
            Err(Stop::Error(e)) => assert_eq!(e.message, "unknown events: ['weather', 'weather']"),
            _ => panic!("expected INVALID_ARGUMENT error"),
        }
    }

    #[test]
    fn parse_event_line_checks_object_type_and_required_keys() {
        assert!(
            parse_event_line(&json!({
                "type": "event",
                "protocol_version": 3,
                "event": "tempo",
                "ts": 1.0,
                "data": {"tempo": 120.0},
                "dropped": 0
            }))
            .is_ok()
        );

        assert_eq!(
            parse_event_line(&json!("nope")).unwrap_err().code,
            "PROTOCOL_INVALID_RESPONSE"
        );
        let wrong_type = parse_event_line(&json!({"ok": true})).unwrap_err();
        assert_eq!(wrong_type.message, "Expected an event line, got type=None");

        let missing = parse_event_line(&json!({"type": "event", "event": "tempo"})).unwrap_err();
        assert!(missing.message.contains("Event line is missing keys:"));
    }

    #[test]
    fn event_stream_round_trip_and_count_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(req["type"], "subscribe");
            assert_eq!(req["name"], "events");
            assert_eq!(req["args"]["events"], json!(["tempo"]));

            let ack = json!({
                "ok": true,
                "request_id": req["request_id"],
                "protocol_version": 3,
                "result": {"subscribed": ["tempo"]},
                "error": null
            });
            let ev1 = json!({
                "type": "event", "protocol_version": 3, "event": "tempo",
                "ts": 1.0, "data": {"tempo": 128.0}, "dropped": 0
            });
            let ev2 = json!({
                "type": "event", "protocol_version": 3, "event": "tempo",
                "ts": 2.0, "data": {"tempo": 130.0}, "dropped": 0
            });
            for payload in [ack, ev1, ev2] {
                let mut out = serde_json::to_string(&payload).unwrap();
                out.push('\n');
                reader.get_mut().write_all(out.as_bytes()).unwrap();
            }
            reader.get_mut().flush().unwrap();
        });

        let settings = test_settings(port);
        let mut stream = EventStream::new(&settings, vec!["tempo".to_string()], Some(2000))
            .ok()
            .unwrap();
        let subscribed = stream.open().unwrap().to_vec();
        assert_eq!(subscribed, vec!["tempo".to_string()]);

        let mut received = Vec::new();
        stream
            .stream(Some(1), |ev| received.push(ev.clone()))
            .unwrap();
        stream.close();
        server.join().unwrap();

        assert_eq!(received.len(), 1);
        assert_eq!(received[0]["data"]["tempo"], json!(128.0));
    }

    #[test]
    fn event_stream_surfaces_remote_error_and_connection_closed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            let err_resp = json!({
                "ok": false,
                "request_id": req["request_id"],
                "protocol_version": 3,
                "result": null,
                "error": {"code": "INVALID_ARGUMENT", "message": "bad event", "hint": "fix", "details": {}}
            });
            let mut out = serde_json::to_string(&err_resp).unwrap();
            out.push('\n');
            reader.get_mut().write_all(out.as_bytes()).unwrap();
            reader.get_mut().flush().unwrap();

            // Second connection reads the subscribe line, then closes without a response.
            let (stream2, _) = listener.accept().unwrap();
            let mut reader2 = BufReader::new(stream2);
            let mut line2 = String::new();
            reader2.read_line(&mut line2).unwrap();
            drop(reader2);
        });

        let settings = test_settings(port);
        let mut stream = EventStream::new(&settings, vec![], None).ok().unwrap();
        let err = stream.open().unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert_eq!(err.exit_code, ExitCode::InvalidArgument);

        let mut stream2 = EventStream::new(&settings, vec![], None).ok().unwrap();
        let err2 = stream2.open().unwrap_err();
        assert_eq!(err2.code, "PROTOCOL_CONNECTION_CLOSED");
        assert_eq!(err2.exit_code, ExitCode::ProtocolMismatch);

        server.join().unwrap();
    }
}
