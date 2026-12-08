//! TCP JSONL protocol v3 request/response validation, as in `src/ableton_cli/client/protocol.py`.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::errors::AppError;
use crate::output;
use crate::pystr;

pub const IDEMPOTENCY_KEY_MAX_LENGTH: usize = 128;

const REQUIRED_RESPONSE_KEYS: [&str; 5] =
    ["error", "ok", "protocol_version", "request_id", "result"];

#[derive(Clone, Debug)]
pub struct Request {
    pub request_type: &'static str,
    pub name: String,
    pub args: Map<String, Value>,
    pub meta: Map<String, Value>,
    pub request_id: String,
    pub protocol_version: i64,
}

impl Request {
    pub fn to_object(&self) -> Map<String, Value> {
        output::object(json!({
            "type": self.request_type,
            "name": self.name,
            "args": Value::Object(self.args.clone()),
            "meta": Value::Object(self.meta.clone()),
            "request_id": self.request_id,
            "protocol_version": self.protocol_version,
        }))
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub ok: bool,
    #[allow(dead_code)]
    pub request_id: String,
    #[allow(dead_code)]
    pub protocol_version: i64,
    pub result: Option<Map<String, Value>>,
    pub error: Option<Map<String, Value>>,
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
    // RFC 4122 v4 version and variant bits.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut hex = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn validated_idempotency_key(value: &str) -> Result<String, AppError> {
    if value.is_empty() {
        return Err(AppError::invalid_argument(
            "idempotency_key must be a non-empty string",
            "Pass a stable opaque token, or omit idempotency_key entirely.",
        ));
    }
    let char_len = value.chars().count();
    if char_len > IDEMPOTENCY_KEY_MAX_LENGTH {
        return Err(AppError::invalid_argument(
            format!(
                "idempotency_key must be at most {IDEMPOTENCY_KEY_MAX_LENGTH} characters, got {char_len}"
            ),
            "Use a short opaque token such as a uuid4 hex.",
        ));
    }
    Ok(value.to_string())
}

pub fn make_request(
    name: &str,
    args: Map<String, Value>,
    protocol_version: i64,
    meta: Option<Map<String, Value>>,
    idempotency_key: Option<&str>,
) -> Result<Request, AppError> {
    let mut request_meta = meta.unwrap_or_default();
    if let Some(key) = idempotency_key {
        let validated = validated_idempotency_key(key)?;
        request_meta.insert("idempotency_key".to_string(), Value::String(validated));
    }
    Ok(Request {
        request_type: "command",
        name: name.to_string(),
        args,
        meta: request_meta,
        request_id: new_request_id(),
        protocol_version,
    })
}

fn py_sorted_list_repr<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let sorted: BTreeSet<&str> = items.collect();
    let parts: Vec<String> = sorted.into_iter().map(pystr::repr_str).collect();
    format!("[{}]", parts.join(", "))
}

fn require_response_string<'a>(
    payload: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, AppError> {
    match payload.get(key) {
        Some(Value::String(text)) if !text.is_empty() => Ok(text.as_str()),
        _ => Err(AppError::protocol_error(
            "PROTOCOL_INVALID_RESPONSE",
            format!("'{key}' must be a non-empty string"),
            "Update Remote Script response format.",
        )),
    }
}

pub fn parse_response(
    payload: &Map<String, Value>,
    expected_request_id: &str,
    expected_protocol: i64,
) -> Result<Response, AppError> {
    let missing: Vec<&str> = REQUIRED_RESPONSE_KEYS
        .iter()
        .copied()
        .filter(|k| !payload.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(AppError::protocol_error(
            "PROTOCOL_INVALID_RESPONSE",
            format!(
                "Invalid response payload, missing keys: {}",
                py_sorted_list_repr(missing.into_iter())
            ),
            "Ensure the Remote Script protocol implementation matches the CLI.",
        ));
    }

    let extra: Vec<&str> = payload
        .keys()
        .map(String::as_str)
        .filter(|k| !REQUIRED_RESPONSE_KEYS.contains(k))
        .collect();
    if !extra.is_empty() {
        return Err(AppError::protocol_error(
            "PROTOCOL_INVALID_RESPONSE",
            format!(
                "Invalid response payload, unexpected keys: {}",
                py_sorted_list_repr(extra.into_iter())
            ),
            "Return only the stable Remote Script response fields.",
        ));
    }

    let response_protocol = match payload.get("protocol_version") {
        Some(Value::Number(num)) => match num.as_i64() {
            Some(v) => v,
            None => {
                return Err(AppError::protocol_error(
                    "PROTOCOL_INVALID_RESPONSE",
                    "protocol_version must be an integer",
                    "Set matching protocol versions on both sides (--protocol-version or 'ableton-cli config set protocol_version <n>').",
                ));
            }
        },
        _ => {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "protocol_version must be an integer",
                "Set matching protocol versions on both sides (--protocol-version or 'ableton-cli config set protocol_version <n>').",
            ));
        }
    };

    if response_protocol < 1 {
        return Err(AppError::protocol_error(
            "PROTOCOL_INVALID_RESPONSE",
            "protocol_version must be a positive integer",
            "Use a positive protocol version on both sides.",
        ));
    }
    if response_protocol != expected_protocol {
        return Err(AppError::protocol_error(
            "PROTOCOL_VERSION_MISMATCH",
            format!(
                "Protocol version mismatch (cli={expected_protocol}, remote={response_protocol})"
            ),
            "Align protocol_version in CLI and Remote Script (--protocol-version or 'ableton-cli config set protocol_version <n>').",
        ));
    }

    let request_id = match payload.get("request_id") {
        Some(Value::String(id)) if !id.is_empty() => id.as_str(),
        _ => {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "request_id must be a non-empty string",
                "Return the request_id string from the matching request.",
            ));
        }
    };
    if request_id != expected_request_id {
        return Err(AppError::protocol_error(
            "PROTOCOL_REQUEST_ID_MISMATCH",
            format!("request_id mismatch (expected={expected_request_id}, actual={request_id})"),
            "Check request routing in the Remote Script server.",
        ));
    }

    let ok = match payload.get("ok") {
        Some(Value::Bool(flag)) => *flag,
        _ => {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'ok' must be a boolean in response payload",
                "Update Remote Script response format.",
            ));
        }
    };

    let result = match payload.get("result") {
        Some(Value::Null) | None => None,
        Some(Value::Object(map)) => Some(map.clone()),
        Some(_) => {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'result' must be an object when provided",
                "Return JSON object for result payloads.",
            ));
        }
    };

    let error = match payload.get("error") {
        Some(Value::Null) | None => None,
        Some(Value::Object(map)) => Some(map.clone()),
        Some(_) => {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'error' must be an object when provided",
                "Return structured error payload with code/message.",
            ));
        }
    };

    if ok {
        if error.is_some() {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'error' must be null for successful responses",
                "Set error to null when ok is true.",
            ));
        }
        if result.is_none() {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'result' must be an object for successful responses",
                "Return an object result payload when ok is true.",
            ));
        }
    } else {
        if result.is_some() {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'result' must be null for error responses",
                "Set result to null when ok is false.",
            ));
        }
        if error.is_none() {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'error' must be an object for error responses",
                "Return structured error payload with code/message.",
            ));
        }
    }

    if let Some(ref error_map) = error {
        const ALLOWED_ERROR_KEYS: [&str; 4] = ["code", "details", "hint", "message"];
        let extra_error_keys: Vec<&str> = error_map
            .keys()
            .map(String::as_str)
            .filter(|k| !ALLOWED_ERROR_KEYS.contains(k))
            .collect();
        if !extra_error_keys.is_empty() {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                format!(
                    "'error' has unexpected keys: {}",
                    py_sorted_list_repr(extra_error_keys.into_iter())
                ),
                "Return only code/message/hint/details in error payloads.",
            ));
        }
        require_response_string(error_map, "code")?;
        require_response_string(error_map, "message")?;
        if let Some(hint) = error_map.get("hint")
            && !hint.is_null()
            && !hint.is_string()
        {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'error.hint' must be a string or null when provided",
                "Return a string hint or null.",
            ));
        }
        if let Some(details) = error_map.get("details")
            && !details.is_null()
            && !details.is_object()
        {
            return Err(AppError::protocol_error(
                "PROTOCOL_INVALID_RESPONSE",
                "'error.details' must be an object when provided",
                "Return structured error details as a JSON object.",
            ));
        }
    }

    Ok(Response {
        ok,
        request_id: request_id.to_string(),
        protocol_version: response_protocol,
        result,
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_request_produces_valid_envelope() {
        let req = make_request("ping", Map::new(), 3, None, Some("abc-123")).unwrap();
        assert_eq!(req.request_id.len(), 32);
        assert!(req.request_id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(req.meta["idempotency_key"], json!("abc-123"));
        assert!(make_request("ping", Map::new(), 3, None, Some("")).is_err());
    }

    #[test]
    fn parse_response_validates_fields_and_errors() {
        let ok_payload = output::object(json!({
            "ok": true,
            "request_id": "req1",
            "protocol_version": 3,
            "result": {"ready": true},
            "error": null
        }));
        let parsed = parse_response(&ok_payload, "req1", 3).unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.result.unwrap()["ready"], json!(true));

        let mismatch = parse_response(&ok_payload, "req2", 3).unwrap_err();
        assert_eq!(mismatch.code, "PROTOCOL_REQUEST_ID_MISMATCH");

        let wrong_proto = parse_response(&ok_payload, "req1", 2).unwrap_err();
        assert_eq!(wrong_proto.code, "PROTOCOL_VERSION_MISMATCH");

        let missing = output::object(json!({"ok": true}));
        let err = parse_response(&missing, "req1", 3).unwrap_err();
        assert_eq!(err.code, "PROTOCOL_INVALID_RESPONSE");
        assert!(err.message.contains("missing keys:"));
    }
}
