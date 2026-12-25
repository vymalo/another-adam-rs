//! adam's report of each model call (`usage/v1`).

use serde_json::Value;

use super::a2a::{Events, text, uri};

/// A whole number of a report. In metadata it is a float: 100.0 is 100.
pub fn tokens(call: &Value, name: &str) -> Option<u64> {
    call[name].as_f64().map(|n| n.round() as u64)
}

/// The reports of the calls: a working status with no message carries one each.
pub fn calls(events: &Events) -> Vec<&Value> {
    let reports = events
        .reports(uri::USAGE)
        .into_iter()
        .map(|(_, report)| report);
    reports.filter(|r| !r["call"].is_null()).collect()
}

/// One call on one line. What the provider did not say is not guessed.
pub fn describe(call: &Value) -> String {
    let n = |name: &str| tokens(call, name).map_or("?".into(), |n| n.to_string());
    let or = |name: &str| tokens(call, name).map_or("(not reported)".into(), |n| n.to_string());
    let window = tokens(call, "contextWindow").map_or(String::new(), |n| format!("  window {n}"));
    format!(
        "call {}  model {}  in {}  out {}  total {}  reasoning {}  cached {}{window}  effort {}",
        text(&call["call"]),
        text(&call["model"]),
        n("inputTokens"),
        n("outputTokens"),
        n("totalTokens"),
        or("reasoningTokens"),
        or("cachedInputTokens"),
        call["effort"].as_str().unwrap_or("(none named)"),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_call_is_told_from_the_totals_and_nothing_is_guessed() {
        let update =
            |report: Value| json!({"result": {"statusUpdate": {"metadata": {uri::USAGE: report}}}});
        let call = json!({"call": "c1", "model": "m", "inputTokens": 100.0, "outputTokens": 20.0, "totalTokens": 120.0,
            "cachedInputTokens": 0.0});
        let events = Events(vec![update(call), update(json!({"totals": []}))]);
        let calls = calls(&events);
        assert_eq!(calls.len(), 1);
        let line = describe(calls[0]);
        assert_eq!(
            line,
            "call c1  model m  in 100  out 20  total 120  reasoning (not reported)  cached 0  effort (none named)"
        );
    }
}
