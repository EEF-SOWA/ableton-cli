//! Explicit `NOT_IMPLEMENTED` failures for unimplemented remix/stem operations.

use serde_json::{Map, Value, json};

use crate::errors::{AppError, ExitCode, Stop};

struct UnsupportedSpec {
    reason: &'static str,
    hint: &'static str,
}

fn spec_for(operation: &str) -> Option<UnsupportedSpec> {
    match operation {
        "remix setup-sound" => Some(UnsupportedSpec {
            reason: "instrument selection needs browser targets discovered at run time",
            hint: "Use 'browser search' to find kit/bass/lead targets, then 'browser load-drum-kit' or 'browser load' with the returned uri.",
        }),
        "remix mix-macro" => Some(UnsupportedSpec {
            reason: "the Remote Script cannot create group or return tracks",
            hint: "Create the buses in Live, then set levels with 'track volume set', 'track send set' and 'return-track volume set'.",
        }),
        "remix setup-mix" => Some(UnsupportedSpec {
            reason: "the Remote Script cannot create group or return tracks",
            hint: "Create the buses in Live, then set levels with 'track volume set', 'track send set' and 'return-track volume set'.",
        }),
        "remix setup-returns" => Some(UnsupportedSpec {
            reason: "return-track effects need browser targets discovered at run time",
            hint: "Create returns with 'return-tracks create', load effects onto them in Live, then set levels with 'return-track volume set' and 'track send set'.",
        }),
        "remix setup-sidechain" => Some(UnsupportedSpec {
            reason: "the remix plan does not identify the trigger and target tracks",
            hint: "Insert a Compressor on the target track, route it with 'device sidechain set --type <source>', then dial it in with 'device parameter set-display'.",
        }),
        "remix device-chain apply" => Some(UnsupportedSpec {
            reason: "device chains need browser targets discovered at run time",
            hint: "Use 'browser search' to find each device, then 'browser load' with the returned uri, and 'device parameter set' to dial it in.",
        }),
        "audio stems split" => Some(UnsupportedSpec {
            reason: "no stem separation engine ships with this CLI",
            hint: "Separate stems with an external tool, then register the files with 'audio asset add' and read them back with 'audio stems list'.",
        }),
        _ => None,
    }
}

pub fn fail_unsupported(operation: &str, extra_details: &[(&str, Value)]) -> Stop {
    let spec = spec_for(operation).expect("known unsupported operation");
    let mut details = Map::new();
    details.insert("reason".to_string(), json!("not_implemented"));
    details.insert("operation".to_string(), json!(operation));
    for (k, v) in extra_details {
        details.insert((*k).to_string(), v.clone());
    }
    AppError::with_code(
        "NOT_IMPLEMENTED",
        format!("{operation} is not implemented: {}", spec.reason),
        Some(spec.hint.to_string()),
        ExitCode::ExecutionFailed,
        Some(details),
    )
    .into()
}
