//! Tests of the urgency, batch, provider and park-limit settings.

use super::*;

#[test]
fn model_switch_confirm_is_on_by_default_and_takes_on_or_off() {
    use adam_model::SwitchConfirm;
    let mut vars = model_vars();
    assert_eq!(model_problems(&vars).0.switch_confirm, SwitchConfirm::On);
    for (word, want) in [
        ("on", SwitchConfirm::On),
        ("off", SwitchConfirm::Off),
        (" OFF ", SwitchConfirm::Off),
    ] {
        vars.insert("MODEL_SWITCH_CONFIRM", word);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{word}: {problems:?}");
        assert_eq!(model.switch_confirm, want, "{word}");
    }
    for bad in ["warn", "yes", "true"] {
        vars.insert("MODEL_SWITCH_CONFIRM", bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_SWITCH_CONFIRM must be"),
            "{bad:?}: {problems:?}"
        );
    }
}

/// ADR 0098 slice D10: background mode is off unless the deployment turns it on; the setting
/// reaches the client (`serves` then lists the mechanism); another word, or a wire without
/// background mode, is a startup problem.
#[test]
fn the_background_window_is_off_by_default_and_the_setting_turns_it_on() {
    use adam_model::{Mechanism, ModelClient as _, Urgency};
    use adam_model_responses::BackgroundWindow;
    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.background_window, None);
    let serves = model.client().expect("a client").serves("large");
    assert!(!serves.serves(Urgency::Deferred), "off: the stream only");
    assert!(serves.serves(Urgency::Interactive));

    for (word, want) in [
        ("off", None),
        ("soonest", Some(BackgroundWindow::Soonest)),
        ("2h", Some(BackgroundWindow::TwoHours)),
        (" 8H ", Some(BackgroundWindow::EightHours)),
    ] {
        vars.insert("MODEL_BACKGROUND_WINDOW", word);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{word}: {problems:?}");
        assert_eq!(model.background_window, want, "{word}");
        let serves = model.client().expect("a client").serves("large");
        assert_eq!(serves.serves(Urgency::Deferred), want.is_some(), "{word}");
        if want.is_some() {
            let mechanisms: Vec<Mechanism> =
                serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
            assert_eq!(mechanisms, [Mechanism::Background], "{word}");
        }
    }
    for bad in ["on", "1h", "24h", "true"] {
        vars.insert("MODEL_BACKGROUND_WINDOW", bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_BACKGROUND_WINDOW must be"),
            "{bad:?}: {problems:?}"
        );
    }
    // Another wire has no background mode: a window there is refused, `off` is not.
    vars.insert("MODEL_WIRE", "chat");
    vars.insert("MODEL_BACKGROUND_WINDOW", "2h");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(
            &problems,
            "MODEL_BACKGROUND_WINDOW only fits MODEL_WIRE=responses"
        ),
        "{problems:?}"
    );
    vars.insert("MODEL_BACKGROUND_WINDOW", "off");
    assert!(model_problems(&vars).1.is_empty());
}

/// ADR 0098 slices D4 and D5: a batch is off by default; the setting turns it on for the wires
/// that have one, the chat wire included (`serves` then lists the mechanism).
#[test]
fn the_batch_setting_is_off_by_default_and_turns_the_providers_batch_on() {
    use adam_model::{Mechanism, ModelClient as _, Urgency};
    for wire in ["responses", "anthropic"] {
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", wire);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{wire}: {problems:?}");
        assert!(!model.batch);
        let serves = model.client().expect("a client").serves("large");
        assert!(!serves.serves(Urgency::Bulk), "{wire}: off");

        for on in ["true", "1", "TRUE"] {
            vars.insert("MODEL_BATCH", on);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{wire} {on}: {problems:?}");
            assert!(model.batch);
            let serves = model.client().expect("a client").serves("large");
            let mechanisms: Vec<Mechanism> =
                serves.at(Urgency::Bulk).map(|s| s.mechanism).collect();
            assert_eq!(mechanisms, [Mechanism::Batch], "{wire} {on}");
        }
        vars.insert("MODEL_BATCH", "false");
        assert!(!model_problems(&vars).0.batch);
    }
    let mut vars = model_vars();
    vars.insert("MODEL_WIRE", "chat");
    vars.insert("MODEL_BATCH", "true");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "chat batch: {problems:?}");
    let serves = model.client().expect("a client").serves("large");
    let batch = serves.at(Urgency::Bulk).next().expect("batch on chat");
    assert_eq!(batch.mechanism, Mechanism::Batch);
    assert_eq!(batch.wires, vec![adam_model::Wire::Chat]);
    // DeepInfra offers it on chat (ADR 0098 slice D12): served, not refused.
    vars.insert("MODEL_PROVIDER", "deepinfra");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "deepinfra chat batch: {problems:?}");
    let serves = model.client().expect("a client").serves("large");
    assert!(serves.serves(Urgency::Bulk), "deepinfra + chat + batch");
    vars.remove("MODEL_PROVIDER");
    vars.insert("MODEL_BATCH", "false");
    assert!(model_problems(&vars).1.is_empty(), "off is fine on chat");
    vars.insert("MODEL_BATCH", "maybe");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(&problems, "MODEL_BATCH must be true or false"),
        "{problems:?}"
    );
}

/// ADR 0098 slice D6: no provider by default (the client is held to nothing); each word names a
/// provider whose offers narrow `serves`; a wire it does not speak, a mechanism it does not
/// offer and any other word are startup problems.
#[test]
fn the_provider_setting_holds_the_client_to_what_the_provider_offers() {
    use adam_model::{Mechanism, ModelClient as _, Provider, Urgency};
    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(
        problems.is_empty() && model.provider.is_none(),
        "{problems:?}"
    );
    vars.insert("MODEL_PROVIDER", "  ");
    assert!(model_problems(&vars).0.provider.is_none(), "blank is unset");

    for (word, provider) in [
        ("deepinfra", Provider::DeepInfra),
        ("OpenRouter", Provider::OpenRouter),
        ("together", Provider::Together),
    ] {
        let mut vars = model_vars();
        vars.insert("MODEL_PROVIDER", word);
        vars.insert("MODEL_WIRE", "chat");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{word}: {problems:?}");
        assert_eq!(model.provider, Some(provider));
        let serves = model.client().expect("a client").serves("large");
        assert!(serves.serves(Urgency::Interactive), "{word}");
    }

    // DeepInfra's flex is on its chat wire, and `spot` is not its tier.
    let mut vars = model_vars();
    vars.insert("MODEL_PROVIDER", "deepinfra");
    vars.insert("MODEL_WIRE", "chat");
    vars.insert("MODEL_SERVICE_TIER", "flex");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    let serves = model.client().expect("a client").serves("large");
    let tiers: Vec<Mechanism> = serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
    assert_eq!(tiers, [Mechanism::Tier]);
    vars.insert("MODEL_SERVICE_TIER", "spot");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(
            &problems,
            "MODEL_PROVIDER=deepinfra does not accept the service tier `spot`"
        ),
        "{problems:?}"
    );
    // The others declare no tier at all.
    vars.insert("MODEL_PROVIDER", "openrouter");
    vars.insert("MODEL_SERVICE_TIER", "flex");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(
            &problems,
            "MODEL_PROVIDER with MODEL_SERVICE_TIER: openrouter declares no `tier`"
        ),
        "{problems:?}"
    );

    // A combination refused: DeepInfra with the default (responses) wire, and with it set.
    for wire in [None, Some("responses")] {
        let mut vars = model_vars();
        vars.insert("MODEL_PROVIDER", "deepinfra");
        if let Some(wire) = wire {
            vars.insert("MODEL_WIRE", wire);
        }
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(
                &problems,
                "MODEL_PROVIDER=deepinfra is declared to speak the `chat` wire, not `responses`"
            ),
            "{wire:?}: {problems:?}"
        );
    }
    // The Messages wire is declared for none of them.
    let mut vars = model_vars();
    vars.insert("MODEL_PROVIDER", "together");
    vars.insert("MODEL_WIRE", "anthropic");
    assert!(mentions(
        &model_problems(&vars).1,
        "MODEL_PROVIDER=together is declared"
    ));

    // OpenRouter and Together batch in their own APIs: no client speaks them, so it is refused.
    for word in ["openrouter", "together"] {
        let mut vars = model_vars();
        vars.insert("MODEL_PROVIDER", word);
        vars.insert("MODEL_BATCH", "true");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_PROVIDER with MODEL_BATCH:")
                && problems.iter().any(|p| p.contains("its own API")),
            "{word}: {problems:?}"
        );
        // Background mode is OpenAI's: none of the three declares it.
        let mut vars = model_vars();
        vars.insert("MODEL_PROVIDER", word);
        vars.insert("MODEL_BACKGROUND_WINDOW", "2h");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_PROVIDER with MODEL_BACKGROUND_WINDOW:"),
            "{word}: {problems:?}"
        );
    }

    // Any other word.
    let mut vars = model_vars();
    vars.insert("MODEL_PROVIDER", "openai");
    let (model, problems) = model_problems(&vars);
    assert!(model.provider.is_none());
    assert!(
        mentions(&problems, "MODEL_PROVIDER must be"),
        "{problems:?}"
    );
}

/// ADR 0098 slice D7: no tier by default; `flex` and `spot` reach the client (`serves` lists the
/// tier), the budget is read over the default and `fall_back` follows the urgency fallback; a
/// tier or a budget on another wire, or a budget without a tier, is a startup problem.
#[test]
fn the_service_tier_and_its_budget_reach_the_chat_client_and_are_refused_elsewhere() {
    use adam_model::{Fallback, Mechanism, ModelClient as _, Urgency};
    use adam_model_openai::{ServiceTier, TierBudget};
    let mut vars = model_vars();
    vars.insert("MODEL_WIRE", "chat");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!((model.service_tier, model.tier_budget), (None, None));
    assert!(
        !model
            .client()
            .expect("a client")
            .serves("large")
            .serves(Urgency::Deferred)
    );

    for (word, tier) in [("flex", ServiceTier::Flex), (" SPOT ", ServiceTier::Spot)] {
        vars.insert("MODEL_SERVICE_TIER", word);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{word}: {problems:?}");
        assert_eq!(model.service_tier, Some(tier));
        assert_eq!(model.tier_budget, Some(TierBudget::default()));
        let serves = model.client().expect("a client").serves("large");
        let mechanisms: Vec<Mechanism> =
            serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
        assert_eq!(mechanisms, [Mechanism::Tier], "{word}");
    }

    vars.insert("MODEL_TIER_BUDGET_RETRIES", "0");
    vars.insert("MODEL_TIER_BUDGET_BACKOFF", "500ms");
    vars.insert("MODEL_TIER_BUDGET_MAX_WAIT", "1m");
    vars.insert("MODEL_URGENCY_FALLBACK", "fail");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        model.tier_budget,
        Some(TierBudget {
            retries: 0,
            backoff: Duration::from_millis(500),
            max_wait: Duration::from_secs(60),
            fall_back: false,
        })
    );
    assert_eq!(model.urgency.fallback, Fallback::Fail);

    for (name, bad) in [
        ("MODEL_SERVICE_TIER", "standard"),
        ("MODEL_TIER_BUDGET_RETRIES", "11"),
        ("MODEL_TIER_BUDGET_RETRIES", "-1"),
        ("MODEL_TIER_BUDGET_BACKOFF", "0ms"),
        ("MODEL_TIER_BUDGET_BACKOFF", "2 weeks"),
        ("MODEL_TIER_BUDGET_MAX_WAIT", "1h"),
    ] {
        let mut vars = vars.clone();
        vars.insert(name, bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, &format!("{name} must be")),
            "{name}={bad}: {problems:?}"
        );
    }

    // A tier is a parameter of the chat wire only.
    for wire in ["responses", "anthropic"] {
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", wire);
        vars.insert("MODEL_SERVICE_TIER", "flex");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_SERVICE_TIER only fits MODEL_WIRE=chat"),
            "{wire}: {problems:?}"
        );
    }
    // A budget needs its tier.
    let mut vars = model_vars();
    vars.insert("MODEL_WIRE", "chat");
    vars.insert("MODEL_TIER_BUDGET_RETRIES", "1");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(
            &problems,
            "MODEL_TIER_BUDGET_RETRIES is for MODEL_SERVICE_TIER"
        ),
        "{problems:?}"
    );
}

/// ADR 0098 slice D4: the cap on a job's wait is unset by default (the mechanism's window), reads
/// its time into the urgency policy, and is refused without a mechanism that makes jobs.
#[test]
fn the_job_cap_is_read_into_the_urgency_policy_and_needs_a_job_mechanism() {
    let mut vars = model_vars();
    assert_eq!(model_problems(&vars).0.urgency.job_max_wait, None);
    vars.insert("MODEL_BATCH", "true");
    for (word, secs) in [
        ("6h", 6 * 3600),
        ("3600", 3600),
        (" 2d ", 2 * 86_400),
        ("60s", 60),
    ] {
        vars.insert("MODEL_JOB_MAX_WAIT", word);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{word}: {problems:?}");
        assert_eq!(
            model.urgency.job_max_wait,
            Some(Duration::from_secs(secs)),
            "{word}"
        );
    }
    // Background mode makes jobs too.
    let mut vars = model_vars();
    vars.insert("MODEL_BACKGROUND_WINDOW", "2h");
    vars.insert("MODEL_JOB_MAX_WAIT", "1h");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.urgency.job_max_wait, Some(Duration::from_secs(3600)));

    for bad in ["59s", "31d", "soon", "1.5h", "-1"] {
        let mut vars = model_vars();
        vars.insert("MODEL_BATCH", "true");
        vars.insert("MODEL_JOB_MAX_WAIT", bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_JOB_MAX_WAIT must be"),
            "{bad}: {problems:?}"
        );
    }
    // No job mechanism: the cap would mean nothing.
    let mut vars = model_vars();
    vars.insert("MODEL_JOB_MAX_WAIT", "1h");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(&problems, "MODEL_JOB_MAX_WAIT is for provider jobs"),
        "{problems:?}"
    );
}

/// ADR 0098 slice D8: no hours, no off-peak mechanism; hours declare it; a bad form is a startup problem.
#[test]
fn peak_hours_declare_the_off_peak_mechanism_and_a_bad_form_is_refused() {
    use adam_model::{Mechanism, ModelClient as _, Urgency};
    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.peak_hours.is_none());
    assert!(
        !model
            .client()
            .expect("a client")
            .serves("large")
            .serves(Urgency::Deferred)
    );

    vars.insert("MODEL_PEAK_HOURS", "Mon-Fri 01:00-04:00,06:00-10:00 UTC");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.peak_hours.is_some());
    let serves = model.client().expect("a client").serves("large");
    let mechanisms: Vec<Mechanism> = serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
    assert_eq!(mechanisms, [Mechanism::OffPeak]);

    for bad in [
        "Mon-Fri 01:00-04:00",
        "Mon-Fri 01:00-04:00 CET",
        "nonsense",
        "* 00:00-24:00 UTC",
    ] {
        vars.insert("MODEL_PEAK_HOURS", bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_PEAK_HOURS must be"),
            "{bad:?}: {problems:?}"
        );
    }
    vars.insert("MODEL_PEAK_HOURS", "  ");
    assert!(model_problems(&vars).1.is_empty(), "blank is unset");
}

/// ADR 0098 slice D1: the three urgency settings default to no ceiling, the nearest level and
/// any retention; they take their words in any case; any other word is a startup problem.
#[test]
fn the_urgency_settings_default_take_their_words_and_refuse_the_rest() {
    use adam_model::{DeferredOrder, Fallback, RetentionPolicy, Urgency, UrgencyPolicy};
    let mut vars = model_vars();
    assert_eq!(model_problems(&vars).0.urgency, UrgencyPolicy::default());
    assert_eq!(UrgencyPolicy::default().ceiling, Urgency::Bulk);
    vars.insert("MODEL_URGENCY_CEILING", " Interactive ");
    vars.insert("MODEL_URGENCY_FALLBACK", "FAIL");
    vars.insert("MODEL_URGENCY_RETENTION", "forbid");
    vars.insert("MODEL_URGENCY_DEFERRED_ORDER", " Off-Peak-First ");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        model.urgency,
        UrgencyPolicy {
            ceiling: Urgency::Interactive,
            fallback: Fallback::Fail,
            retention: RetentionPolicy::Forbid,
            job_max_wait: None,
            deferred_order: DeferredOrder::OffPeakFirst,
        }
    );
    for (name, expect) in [
        ("MODEL_URGENCY_CEILING", "MODEL_URGENCY_CEILING must be"),
        ("MODEL_URGENCY_FALLBACK", "MODEL_URGENCY_FALLBACK must be"),
        ("MODEL_URGENCY_RETENTION", "MODEL_URGENCY_RETENTION must be"),
        (
            "MODEL_URGENCY_DEFERRED_ORDER",
            "MODEL_URGENCY_DEFERRED_ORDER must be",
        ),
    ] {
        for bad in ["", "warn", "batch", "1", "tier", "off-peak"] {
            let mut vars = model_vars();
            vars.insert(name, bad);
            let (_, problems) = model_problems(&vars);
            // An empty value is the same as unset (`not_blank`), so it is the default.
            if bad.is_empty() {
                assert!(problems.is_empty(), "{name}={bad:?}: {problems:?}");
            } else {
                assert!(mentions(&problems, expect), "{name}={bad:?}: {problems:?}");
            }
        }
    }
}

#[test]
fn model_park_limit_is_a_day_by_default_and_a_minute_to_thirty_days() {
    let mut vars = model_vars();
    assert_eq!(
        model_problems(&vars).0.park_limit,
        Duration::from_secs(86_400)
    );
    for (raw, secs) in [
        ("3600", 3600),
        ("90m", 5400),
        ("2h", 7200),
        ("60s", 60),
        ("30d", 30 * 86_400),
        (" 12h ", 43_200),
    ] {
        vars.insert("MODEL_PARK_LIMIT", raw);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{raw}: {problems:?}");
        assert_eq!(model.park_limit, Duration::from_secs(secs), "{raw}");
    }
    for bad in [
        "59",
        "31d",
        "0",
        "1w",
        "-5m",
        "h",
        "1.5h",
        "24 h",
        "99999999999999999999d",
    ] {
        vars.insert("MODEL_PARK_LIMIT", bad);
        assert!(
            mentions(&model_problems(&vars).1, "MODEL_PARK_LIMIT"),
            "{bad} is refused"
        );
    }
}
