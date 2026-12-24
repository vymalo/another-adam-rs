//! The urgency settings (ADR 0098).

use super::*;

/// One value, and the variable the worker's file must give it.
fn case(t: &mut Sheet, var: &str, value: &str, want: &str, more: &[&str]) {
    let r = t.render(tagged().string(value).sets(more));
    t.check(
        &format!("urgency {value}: the worker's file has {var}={want}"),
        r.setting_is(Worker, var, want),
    );
}

pub fn run(t: &mut Sheet) {
    // The urgency settings (ADR 0098): all empty by default, so the default render (the golden) does not move; each
    // value set renders its key of adam.yaml on the workers; what the binary would refuse (exit 78) the chart refuses.
    let r = t.render(tagged());
    t.check(
        "urgency unset: the render equals the golden",
        r.is_golden("combined"),
    );
    t.check("urgency unset: no urgency key is rendered", r.lacks("MODEL_(URGENCY|BATCH|SERVICE_TIER|TIER_BUDGET|JOB_MAX_WAIT|PEAK_HOURS|PROVIDER|BACKGROUND)"));
    case(
        t,
        "MODEL_URGENCY_CEILING",
        "config.modelUrgencyCeiling=deferred",
        "deferred",
        &[],
    );
    case(
        t,
        "MODEL_URGENCY_FALLBACK",
        "config.modelUrgencyFallback=fail",
        "fail",
        &[],
    );
    case(
        t,
        "MODEL_URGENCY_DEFERRED_ORDER",
        "config.modelUrgencyDeferredOrder=off-peak-first",
        "off-peak-first",
        &[],
    );
    case(
        t,
        "MODEL_URGENCY_RETENTION",
        "config.modelUrgencyRetention=forbid",
        "forbid",
        &[],
    );
    case(
        t,
        "MODEL_BACKGROUND_WINDOW",
        "config.modelBackgroundWindow=2h",
        "2h",
        &[],
    );
    case(
        t,
        "MODEL_SERVICE_TIER",
        "config.modelServiceTier=flex",
        "flex",
        &["config.modelWire=chat"],
    );
    case(
        t,
        "MODEL_PROVIDER",
        "config.modelProvider=deepinfra",
        "deepinfra",
        &[],
    );
    case(
        t,
        "MODEL_PEAK_HOURS",
        r"config.modelPeakHours=Mon-Fri 01:00-04:00\,06:00-10:00 UTC",
        "Mon-Fri 01:00-04:00,06:00-10:00 UTC",
        &[],
    );
    case(
        t,
        "MODEL_TIER_BUDGET_BACKOFF",
        "config.modelTierBudgetBackoff=2s",
        "2s",
        &["config.modelServiceTier=flex", "config.modelWire=chat"],
    );
    case(
        t,
        "MODEL_TIER_BUDGET_MAX_WAIT",
        "config.modelTierBudgetMaxWait=30s",
        "30s",
        &["config.modelServiceTier=flex", "config.modelWire=chat"],
    );
    case(
        t,
        "MODEL_JOB_MAX_WAIT",
        "config.modelJobMaxWait=6h",
        "6h",
        &["config.modelBatch=true"],
    );
    let r = t.render(
        tagged()
            .set("config.modelTierBudgetRetries=0")
            .set("config.modelServiceTier=flex")
            .set("config.modelWire=chat"),
    );
    t.check(
        "urgency: a retries of 0 is rendered, as 0",
        r.setting_is(Worker, "MODEL_TIER_BUDGET_RETRIES", "0"),
    );
    let r = t.render(tagged().set("config.modelBatch=true"));
    t.check(
        "urgency: modelBatch=true is MODEL_BATCH=true",
        r.setting_is(Worker, "MODEL_BATCH", "true"),
    );
    let r = t.render(tagged().set("config.modelBatch=false"));
    t.check(
        "urgency: modelBatch=false is rendered as false",
        r.setting_is(Worker, "MODEL_BATCH", "false"),
    );
    let r = t.render(
        tagged()
            .set("config.modelBatch=true")
            .set("config.role=control-plane"),
    );
    t.check(
        "urgency: a control plane runs no model: nothing rendered",
        r.lacks("MODEL_BATCH"),
    );
    for bad in [
        "config.modelUrgencyCeiling=lazy",
        "config.modelUrgencyFallback=nope",
        "config.modelUrgencyDeferredOrder=x",
        "config.modelUrgencyRetention=x",
        "config.modelBackgroundWindow=4h",
        "config.modelProvider=openai",
        "config.modelBatch=maybe",
        "config.modelPeakHours=Mon-Fri",
        "config.modelPeakHours=Mon-Fri 01:00-04:00 PST",
        "config.modelJobMaxWait=30s",
        "config.modelJobMaxWait=31d",
        "config.modelUrgencyCeiling=Bulk",
    ] {
        t.refused(
            &format!("urgency: {bad} is refused"),
            tagged().string(bad).set("config.modelBatch=true"),
        );
    }
    t.refused(
        "urgency: a tier budget without a tier is refused",
        tagged().set("config.modelTierBudgetRetries=2"),
    );
    t.refused(
        "urgency: a retries of 11 is refused",
        tagged()
            .set("config.modelTierBudgetRetries=11")
            .set("config.modelServiceTier=flex")
            .set("config.modelWire=chat"),
    );
    t.refused(
        "urgency: a backoff of 6m is refused",
        tagged()
            .set("config.modelTierBudgetBackoff=6m")
            .set("config.modelServiceTier=flex")
            .set("config.modelWire=chat"),
    );
    t.refused(
        "urgency: a service tier on the responses wire is refused",
        tagged().set("config.modelServiceTier=flex"),
    );
    let r = t.render(
        tagged()
            .set("config.modelBatch=true")
            .set("config.modelWire=chat"),
    );
    t.check(
        "urgency: a batch on the chat wire is accepted (ADR 0098 D12)",
        r.setting_is(Worker, "MODEL_BATCH", "true"),
    );
    t.refused(
        "urgency: a job wait without a batch or a background window is refused",
        tagged().set("config.modelJobMaxWait=6h"),
    );
    t.refused(
        "urgency: the same variable in extraEnv is refused",
        tagged()
            .set("config.modelUrgencyCeiling=bulk")
            .string("config.extraEnv.MODEL_URGENCY_CEILING=bulk"),
    );
    let e = t.error(tagged().string("config.modelUrgencyCeiling=lazy"));
    t.check(
        "urgency: the error names the value and the variable",
        e.has("modelUrgencyCeiling.*MODEL_URGENCY_CEILING"),
    );
}
