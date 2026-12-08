//! Large-array JSON compaction, as in `src/ableton_cli/compact.py`.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

pub const LARGE_ARRAY_THRESHOLD: usize = 20;

fn py_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_i64() || n.is_u64() {
                "int"
            } else {
                "float"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn item_type(values: &[Value]) -> &'static str {
    if values.is_empty() {
        return "empty";
    }
    let types: BTreeSet<&'static str> = values.iter().map(py_type_name).collect();
    if types.len() == 1 {
        types.into_iter().next().unwrap_or("mixed")
    } else {
        "mixed"
    }
}

pub fn compact_payload(payload: Value, threshold: usize) -> Value {
    let Value::Object(mut map) = payload else {
        return payload;
    };
    if map.get("ok") != Some(&Value::Bool(true)) {
        return Value::Object(map);
    }

    let mut refs: Map<String, Value> = Map::new();
    let mut counter: usize = 0;

    fn compact_value(
        value: Value,
        path: &str,
        threshold: usize,
        counter: &mut usize,
        refs: &mut Map<String, Value>,
    ) -> Value {
        match value {
            Value::Array(items) => {
                if items.len() > threshold {
                    *counter += 1;
                    let ref_name = format!("ref_{}", *counter);
                    let count = items.len();
                    let kind = item_type(&items);
                    let summary = json!({
                        "count": count,
                        "item_type": kind,
                    });
                    refs.insert(
                        ref_name.clone(),
                        json!({
                            "path": path,
                            "count": count,
                            "item_type": kind,
                        }),
                    );
                    json!({
                        "_compact_ref": ref_name,
                        "_compact_summary": summary,
                    })
                } else {
                    Value::Array(
                        items
                            .into_iter()
                            .enumerate()
                            .map(|(index, item)| {
                                compact_value(
                                    item,
                                    &format!("{path}.{index}"),
                                    threshold,
                                    counter,
                                    refs,
                                )
                            })
                            .collect(),
                    )
                }
            }
            Value::Object(entries) => {
                let mut compacted = Map::with_capacity(entries.len());
                for (key, item) in entries {
                    let child_path = format!("{path}.{key}");
                    compacted.insert(
                        key,
                        compact_value(item, &child_path, threshold, counter, refs),
                    );
                }
                Value::Object(compacted)
            }
            other => other,
        }
    }

    let result = map.get("result").cloned().unwrap_or(Value::Null);
    let compacted_result = compact_value(result, "result", threshold, &mut counter, &mut refs);
    map.insert("result".to_string(), compacted_result);
    if !refs.is_empty() {
        map.insert("compact_refs".to_string(), Value::Object(refs));
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_small_arrays_and_errors_untouched() {
        let error = json!({"ok": false, "result": null, "error": {"code": "X"}});
        assert_eq!(compact_payload(error.clone(), 20), error);

        let small = json!({"ok": true, "result": {"items": [1, 2, 3]}});
        let out = compact_payload(small.clone(), 20);
        assert_eq!(out, small);
        assert!(out.get("compact_refs").is_none());
    }

    #[test]
    fn compacts_large_arrays_with_python_type_names() {
        let items: Vec<Value> = (0..25).map(|i| json!({"id": i})).collect();
        let payload = json!({
            "ok": true,
            "result": {"shortcuts": items, "mixed": (0..21).map(|i| if i == 0 { json!("a") } else { json!(i) }).collect::<Vec<_>>()}
        });
        let out = compact_payload(payload, LARGE_ARRAY_THRESHOLD);
        assert_eq!(
            out["result"]["shortcuts"],
            json!({
                "_compact_ref": "ref_1",
                "_compact_summary": {"count": 25, "item_type": "dict"}
            })
        );
        assert_eq!(
            out["compact_refs"]["ref_1"],
            json!({"path": "result.shortcuts", "count": 25, "item_type": "dict"})
        );
        assert_eq!(
            out["compact_refs"]["ref_2"],
            json!({"path": "result.mixed", "count": 21, "item_type": "mixed"})
        );
    }
}
