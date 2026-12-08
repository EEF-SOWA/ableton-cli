//! Lint & integrity findings, matching `liveset/findings.py`.

use serde_json::{Map, Value, json};

pub const MAX_LISTED_ITEMS: usize = 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub severity: &'static str,
    pub code: &'static str,
    pub message: &'static str,
    pub details: Map<String, Value>,
}

impl Finding {
    pub fn to_payload(&self) -> Value {
        json!({
            "severity": self.severity,
            "code": self.code,
            "message": self.message,
            "details": self.details,
        })
    }
}

pub fn listed_details(key: &str, items: Vec<Value>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("count".into(), json!(items.len()));
    let capped: Vec<Value> = items.into_iter().take(MAX_LISTED_ITEMS).collect();
    map.insert(key.into(), Value::Array(capped));
    map
}
