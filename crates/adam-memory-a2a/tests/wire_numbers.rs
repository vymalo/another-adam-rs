//! The counts of `adam.promotion.request/v1` as they cross A2A: a protobuf `Struct` carries every
//! number as a double, so a delegate reads `6.0` where the pass sent `6`. A whole double is that
//! count; anything that is not exactly a whole number in range is refused, never rounded.

use adam_memory_a2a::wire::PromotionRequest;
use serde_json::{Value, json};

fn request(successes: Value, min_runs: Value) -> Value {
    json!({
        "schema": "adam.promotion.request/v1",
        "pass_id": "pass-1",
        "policy": {
            "window_seconds": 86400.0,
            "min_successes": 3.0,
            "min_runs": min_runs,
            "min_conversations": 2.0,
            "min_l1_scopes": 1.0,
            "min_score": 0.5,
            "recent_failures_window": 5.0
        },
        "candidates": [{
            "promotion_id": "p-1",
            "audience": "coder",
            "root_cause": "a stale lockfile",
            "remedy": "regenerate the lockfile",
            "successes": successes,
            "failures": 0.0,
            "runs": 4.0,
            "conversations": 3.0,
            "l1_scopes": ["l1:0123456789abcdef"],
            "score": 0.8
        }]
    })
}

fn parse(value: Value) -> Result<PromotionRequest, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

#[test]
fn whole_doubles_are_the_counts_they_name() {
    let parsed = parse(request(json!(6.0), json!(2.0))).expect("whole doubles are counts");
    assert_eq!(parsed.candidates[0].successes, 6);
    assert_eq!(parsed.candidates[0].runs, 4);
    assert_eq!(parsed.policy.window_seconds, 86_400);
    assert_eq!(parsed.policy.min_runs, 2);
    assert_eq!(parsed.policy.recent_failures_window, 5);
}

#[test]
fn integers_still_read_as_before() {
    let parsed = parse(request(json!(6), json!(2))).expect("integers are counts");
    assert_eq!(parsed.candidates[0].successes, 6);
    assert_eq!(parsed.policy.min_runs, 2);
}

#[test]
fn a_request_written_by_the_pass_reads_back_through_doubles() {
    let sent = parse(request(json!(6), json!(2))).expect("the request");
    // What a Struct hands back: every number a double.
    let mut through = serde_json::to_value(&sent).expect("serialize");
    doubles(&mut through);
    assert_eq!(parse(through).expect("read back"), sent);
}

#[test]
fn what_is_not_exactly_a_whole_count_is_refused() {
    for (successes, why) in [
        (json!(6.5), "a fraction"),
        (json!(-1.0), "a negative double"),
        (json!(-1), "a negative integer"),
        (json!(9_007_199_254_740_994.0_f64), "a double past 2^53"),
        (json!("6"), "a string"),
    ] {
        assert!(
            parse(request(successes.clone(), json!(2.0))).is_err(),
            "{why} ({successes}) was read as a count"
        );
    }
    assert!(
        parse(request(json!(6.0), json!(4_294_967_296.0_f64))).is_err(),
        "a threshold past u32 was read"
    );
    assert!(
        parse(request(json!(6.0), json!(2.5))).is_err(),
        "a fractional threshold was read"
    );
}

fn doubles(value: &mut Value) {
    match value {
        Value::Number(number) => {
            if let Some(double) = number.as_f64() {
                *value = json!(double);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(doubles),
        Value::Object(members) => members.values_mut().for_each(doubles),
        _ => {}
    }
}
