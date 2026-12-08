//! TCP JSONL v3 Ableton client, as in `src/ableton_cli/client/`.

pub mod protocol;
pub mod transport;

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::command_registry;
use crate::config::Settings;
use crate::errors::{AppError, ExitCode};

use self::protocol::{make_request, parse_response};
use self::transport::{JsonTransport, RecordingTransport, ReplayTransport, TcpJsonlTransport};

pub struct AbletonClient {
    settings: Settings,
    read_only: bool,
    read_only_commands: BTreeSet<&'static str>,
    transport: Box<dyn JsonTransport>,
}

impl AbletonClient {
    pub fn new(
        settings: Settings,
        record_path: Option<&str>,
        replay_path: Option<&str>,
        read_only: bool,
    ) -> Result<Self, AppError> {
        if record_path.is_some() && replay_path.is_some() {
            return Err(AppError::invalid_argument(
                "--record and --replay cannot be used together",
                "Choose exactly one of --record or --replay.",
            ));
        }
        let transport: Box<dyn JsonTransport> = if let Some(path) = replay_path {
            Box::new(ReplayTransport::from_path(&PathBuf::from(path))?)
        } else if let Some(path) = record_path {
            let inner = Box::new(TcpJsonlTransport::new(
                settings.host.clone(),
                settings.port,
                settings.timeout_ms,
            ));
            Box::new(RecordingTransport::new(inner, PathBuf::from(path)))
        } else {
            Box::new(TcpJsonlTransport::new(
                settings.host.clone(),
                settings.port,
                settings.timeout_ms,
            ))
        };

        Ok(Self {
            settings,
            read_only,
            read_only_commands: command_registry::read_only_remote_commands(),
            transport,
        })
    }

    pub fn execute_remote_command(
        &mut self,
        name: &str,
        args: Map<String, Value>,
        idempotency_key: Option<&str>,
    ) -> Result<Map<String, Value>, AppError> {
        if self.read_only && !self.read_only_commands.contains(name) {
            return Err(AppError::read_only_violation(name));
        }

        let mut meta = Map::new();
        meta.insert(
            "request_timeout_ms".to_string(),
            Value::Number(self.settings.timeout_ms.into()),
        );
        if let Some(ref token) = self.settings.auth_token {
            meta.insert("auth_token".to_string(), Value::String(token.clone()));
        }

        let request = make_request(
            name,
            args,
            self.settings.protocol_version,
            Some(meta),
            idempotency_key,
        )?;
        let raw_response = self.transport.send(&request.to_object())?;
        let response = parse_response(
            &raw_response,
            &request.request_id,
            self.settings.protocol_version,
        )?;

        if response.ok {
            return Ok(response.result.unwrap_or_default());
        }

        match response.error {
            Some(error_map) => Err(AppError::remote_error(&error_map)),
            None => Err(AppError::with_code(
                "INTERNAL_ERROR",
                "Remote command failed without structured error payload",
                Some("Update Remote Script error handling.".to_string()),
                ExitCode::ExecutionFailed,
                None,
            )),
        }
    }

    pub fn ping(&mut self) -> Result<Map<String, Value>, AppError> {
        self.execute_remote_command("ping", Map::new(), None)
    }
}
