//! Replays the calls recorded from the removed Python implementation.

use audio_analysis_rs::port::onset_candidates;
use serde_json::Value;

/// A plain JSON number, or its text under `$float` or `$num` (`"NaN"`, `"-Infinity"`, `"-0"`).
fn float(value: &Value) -> f64 {
    match value.get("$float").or_else(|| value.get("$num")) {
        Some(text) => text
            .as_str()
            .and_then(|t| t.parse().ok())
            .expect("number text"),
        None => value.as_f64().expect("number"),
    }
}

#[test]
fn recorded_cases_match() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/cases.jsonl");
    let text = std::fs::read_to_string(path).expect("read cases.jsonl");
    let mut count = 0;
    for (index, line) in text.lines().enumerate() {
        let case: Value = serde_json::from_str(line).expect("case JSON");
        let args = case["args"].as_array().expect("args");
        let int = |i: usize| {
            let arg = &args[i];
            arg.as_i64()
                .unwrap_or_else(|| panic!("case {index}: arg {i} is not an int: {arg}"))
        };
        let frames = args[0]["$bytes"].as_array().expect("frames");
        let actual = onset_candidates(
            frames
                .iter()
                .map(|b| b.as_u64().expect("byte") as u8)
                .collect(),
            int(1),
            int(2),
            int(3),
            float(&args[4]),
            float(&args[5]),
            float(&args[6]),
            int(7),
            float(&args[8]),
            float(&args[9]),
        );
        if let Some(error) = case["error"].as_str() {
            // The recording checked the exception type; message wording varies by Python version.
            let kind = |text: &str| text.split(':').next().map(str::to_string);
            let actual = actual.expect_err("recorded error");
            assert_eq!(kind(&actual), kind(error), "case {index}");
        } else {
            let result = case["ok"]["$tuple"].as_array().expect("result tuple");
            let peaks = result[1].as_array().expect("peaks").iter();
            let peaks: Vec<(f64, f64)> = peaks
                .map(|p| (float(&p["$tuple"][0]), float(&p["$tuple"][1])))
                .collect();
            assert_eq!(actual, Ok((float(&result[0]), peaks)), "case {index}");
        }
        count += 1;
    }
    assert_eq!(count, 432);
}
