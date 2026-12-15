//! The catalogue of instruments the service emits: the list a dashboard panel is held to
//! (ANR-1349, ADR 0075).
//!
//! A panel that queries a metric nobody emits is a blank graph nobody notices, and a panel that
//! groups by a label the instrument does not carry is a series the deployment never planned for.
//! So the emitted list is data here, beside the closed label sets of [`crate::labels`], and the
//! dashboards' test (`crates/adam-otel/tests/dashboards.rs`) reads it: every instrument a target of
//! `deploy/dashboards/*.json` declares must be one of [`EMITTED`], and every label it declares must
//! be one the instrument carries.
//!
//! An instrument is listed once it is **created from an OTel meter**, not when ADR 0075 names it:
//! the decision's table is the plan, this list is what a deployment can scrape from the exporter.
//! Not every metric the process can print is here — `adam-service`'s `adam_admission_*` gauges are
//! rendered as Prometheus text by `adam-service`'s `metrics::render`, from no meter at all, and no
//! listener serves them yet; they are the next family to move here. Adding a metric means adding its
//! line here and in the crate that records it, in the same change.

/// The counter of committed run transitions, labelled by the run's state (ANR-1449).
///
/// Recorded by `adam-runtime` where a transition commits: the worker's step commit, a cancel, a
/// wake, and a run failed for an unreadable state.
pub const RUNS: &str = "adam.runs";

/// The histogram of a tool call's latency, labelled by the tool's name (ANR-1454).
///
/// Recorded by `adam-llm-agent` where it dispatches a call, and only when a tool answered: a name no
/// tool or source resolves is not measured, so a model cannot invent a series.
pub const TOOL_DURATION: &str = "adam.tool.duration";

/// The counter of a model call's tokens, by direction and model (ANR-1462).
///
/// Recorded by `adam-llm-agent` where a model call's answer is read: `direction` is `input` or
/// `output`, and `model` is the alias the call was made to — one the deployment configured.
pub const LLM_TOKENS: &str = "adam.llm.tokens";

/// The histogram of one model call's latency in seconds, labelled by the model alias (ANR-1462).
pub const LLM_DURATION: &str = "adam.llm.duration";

/// The gauge of the runs a worker is stepping right now (ANR-1506).
///
/// Recorded by `adam-service` where it reads the store's activity: `StoreActivity::busy` is open
/// runs with a live lease, and the gauge carries **no labels** — it is one number for the service,
/// never a run id or an agent name.
pub const STORE_BUSY: &str = "adam.store.busy";

/// The seconds until the store's next due run, when there is one (ANR-1577).
///
/// Recorded by `adam-service` where it reads the store's activity: `StoreActivity::next_due_at` is
/// the earliest due time of an open run no worker holds. **No labels** — one number for the service,
/// never a run id or an agent name. A store with nothing due emits nothing rather than a zero.
pub const STORE_NEXT_DUE: &str = "adam.store.next_due_seconds";

/// The connections a store's pool holds open right now (ANR-1536).
///
/// Recorded by `adam-service` where it reads `PoolStats::pool_numbers`: the pool's own number,
/// never a run, a statement or a person. The label `pool` is one of
/// [`crate::labels::StorePool`].
pub const STORE_POOL_OPEN: &str = "adam.store.pool.open";

/// The connections a store's pool has idle and ready to hand out (ANR-1536).
///
/// The same source and the same label as [`STORE_POOL_OPEN`].
pub const STORE_POOL_IDLE: &str = "adam.store.pool.idle";

/// The ceiling a store's pool enforces, when it has one (ANR-1536).
///
/// Recorded only when the adapter reports a ceiling: a store whose pool has none emits nothing
/// rather than a zero that would read as "no connections allowed".
pub const STORE_POOL_MAX: &str = "adam.store.pool.max";

/// The counter of what the CPU guard of the run pods flagged, by rule (`R1`, `R2`) and action
/// (`flag`, `stop`) (draft, mining detection).
///
/// Recorded by `adam-env-kubernetes` once per flag. **No run, pod or person label**: a series per
/// run would be a cardinality bomb and a record of who was flagged.
pub const RUN_POD_CPU_GUARD_FLAGS: &str = "adam.run_pod.cpu_guard.flags";

/// The counter of the CPU guard's looks at a pod, by result: `ok`, `unavailable` (metrics could not
/// be read or had no numbers), `no_limit` (the pod has neither a CPU limit nor a request) and
/// `exec_failed` (the pod could not be asked whether a command runs; counted as busy).
pub const RUN_POD_CPU_GUARD_SAMPLES: &str = "adam.run_pod.cpu_guard.samples";

/// The counter of runs the CPU guard stopped. No labels.
pub const RUN_POD_CPU_GUARD_STOPS: &str = "adam.run_pod.cpu_guard.stops";

/// The kind of an instrument, the three ADR 0075 uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A monotonic sum of events: only its rate or its increase over a window means anything.
    Counter,
    /// A value read at a moment.
    Gauge,
    /// A distribution of durations or sizes.
    Histogram,
}

/// One instrument the service emits: its name, its kind, its unit and the labels it may carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instrument {
    /// The OTel name, dotted: `adam.runs`.
    pub name: &'static str,
    /// What kind of instrument it is.
    pub kind: Kind,
    /// The OTel unit, empty when the instrument declares none.
    pub unit: &'static str,
    /// The labels it may carry, from the closed sets in [`crate::labels`] — never an id, a token,
    /// an amount or a person.
    pub labels: &'static [&'static str],
    /// The crate that records it, so a reader knows where the instrument is created.
    pub emitted_by: &'static str,
}

impl Instrument {
    /// The name a Prometheus-compatible backend stores the instrument under.
    ///
    /// The OTel Prometheus exporter and the Prometheus OTLP receiver both turn the dotted name into
    /// an underscored one, append the unit (`s` becomes `_seconds`), and append `_total` to a
    /// counter, so `adam.runs` is scraped as `adam_runs_total` and `adam.tool.duration` as
    /// `adam_tool_duration_seconds` (*verified 2026-11-28*: OpenMetrics 1.0, a `# TYPE foo counter`
    /// family exposes `foo_total`; OTel's Prometheus exporter maps the unit to a suffix).
    pub fn prometheus_name(&self) -> String {
        let base = self.name.replace('.', "_");
        let base = format!("{base}{}", unit_suffix(self.unit));
        match self.kind {
            Kind::Counter if !base.ends_with("_total") => format!("{base}_total"),
            _ => base,
        }
    }
}

/// Every instrument the service emits, in the order a dashboard should list them.
pub const EMITTED: &[Instrument] = &[
    Instrument {
        name: RUNS,
        kind: Kind::Counter,
        unit: "",
        labels: &["state"],
        emitted_by: "adam-runtime",
    },
    Instrument {
        name: STORE_NEXT_DUE,
        kind: Kind::Gauge,
        unit: "s",
        labels: &[],
        emitted_by: "adam-service",
    },
    Instrument {
        name: STORE_BUSY,
        kind: Kind::Gauge,
        unit: "",
        labels: &[],
        emitted_by: "adam-service",
    },
    Instrument {
        name: STORE_POOL_OPEN,
        kind: Kind::Gauge,
        unit: "",
        labels: &["pool"],
        emitted_by: "adam-service",
    },
    Instrument {
        name: STORE_POOL_IDLE,
        kind: Kind::Gauge,
        unit: "",
        labels: &["pool"],
        emitted_by: "adam-service",
    },
    Instrument {
        name: STORE_POOL_MAX,
        kind: Kind::Gauge,
        unit: "",
        labels: &["pool"],
        emitted_by: "adam-service",
    },
    Instrument {
        name: TOOL_DURATION,
        kind: Kind::Histogram,
        unit: "s",
        labels: &["tool"],
        emitted_by: "adam-llm-agent",
    },
    Instrument {
        name: LLM_TOKENS,
        kind: Kind::Counter,
        unit: "",
        labels: &["direction", "model"],
        emitted_by: "adam-llm-agent",
    },
    Instrument {
        name: LLM_DURATION,
        kind: Kind::Histogram,
        unit: "s",
        labels: &["model"],
        emitted_by: "adam-llm-agent",
    },
    Instrument {
        name: RUN_POD_CPU_GUARD_FLAGS,
        kind: Kind::Counter,
        unit: "",
        labels: &["rule", "action"],
        emitted_by: "adam-env-kubernetes",
    },
    Instrument {
        name: RUN_POD_CPU_GUARD_SAMPLES,
        kind: Kind::Counter,
        unit: "",
        labels: &["result"],
        emitted_by: "adam-env-kubernetes",
    },
    Instrument {
        name: RUN_POD_CPU_GUARD_STOPS,
        kind: Kind::Counter,
        unit: "",
        labels: &[],
        emitted_by: "adam-env-kubernetes",
    },
];

/// The suffix a Prometheus-compatible backend appends for an OTel unit.
///
/// Only the units this catalogue declares: seconds, and nothing else (an empty unit adds none).
fn unit_suffix(unit: &str) -> &'static str {
    match unit {
        "s" => "_seconds",
        _ => "",
    }
}

/// The instrument `name` names, or `None` when the service does not emit it.
pub fn emitted(name: &str) -> Option<&'static Instrument> {
    EMITTED.iter().find(|instrument| instrument.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::labels::RunState;

    /// A backend adds the unit and, for a counter, `_total`: the name a dashboard queries is this
    /// one, not the dotted name.
    #[test]
    fn the_prometheus_name_carries_the_unit_and_the_counter_suffix() {
        let runs = emitted(RUNS).expect("adam.runs is emitted");
        assert_eq!(runs.prometheus_name(), "adam_runs_total");
        let tool = emitted(TOOL_DURATION).expect("adam.tool.duration is emitted");
        assert_eq!(tool.prometheus_name(), "adam_tool_duration_seconds");
        let tokens = emitted(LLM_TOKENS).expect("adam.llm.tokens is emitted");
        assert_eq!(tokens.prometheus_name(), "adam_llm_tokens_total");
        let duration = emitted(LLM_DURATION).expect("adam.llm.duration is emitted");
        assert_eq!(duration.prometheus_name(), "adam_llm_duration_seconds");
    }

    /// A duplicate name would make [`emitted`] answer one of two instruments, and a name outside
    /// the `adam.` prefix would be a series nobody can find beside the rest.
    #[test]
    fn the_emitted_names_are_unique_and_under_one_prefix() {
        let mut names: Vec<&str> = EMITTED.iter().map(|instrument| instrument.name).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(
            names.len(),
            count,
            "two instruments share a name: {names:?}"
        );
        for instrument in EMITTED {
            assert!(
                instrument.name.starts_with("adam."),
                "{} is not under the adam. prefix",
                instrument.name
            );
            assert!(
                !instrument.emitted_by.is_empty(),
                "{} does not say which crate records it",
                instrument.name
            );
        }
    }

    /// The list is not empty, so the dashboards' test cannot pass over nothing.
    #[test]
    fn something_is_emitted() {
        assert!(!EMITTED.is_empty());
        assert!(emitted(RUNS).is_some());
        assert!(emitted("adam.nothing").is_none());
    }

    /// The label of the one instrument is the closed set's, spelled the way the instrument spells
    /// it: a dashboard that groups by `state` groups by [`RunState`]'s values.
    #[test]
    fn the_run_label_is_the_closed_sets() {
        let runs = emitted(RUNS).expect("the runs counter is emitted");
        assert_eq!(runs.labels, &["state"]);
        let declared: Vec<&str> = RunState::ALL.iter().map(|state| state.as_str()).collect();
        assert_eq!(declared, vec!["runnable", "parked", "done", "failed"]);
    }

    /// The pool instruments carry one label, `pool`, and its values are the closed
    /// [`crate::labels::StorePool`] set: a dashboard that groups by it groups by an adapter name the
    /// code can build, never a free string.
    #[test]
    fn the_pool_label_is_the_closed_set() {
        use crate::labels::StorePool;

        for name in [STORE_POOL_OPEN, STORE_POOL_IDLE, STORE_POOL_MAX] {
            let instrument = emitted(name).unwrap_or_else(|| panic!("{name} is emitted"));
            assert_eq!(instrument.kind, Kind::Gauge, "{name}");
            assert_eq!(instrument.labels, &["pool"], "{name}");
        }
        let declared: Vec<&str> = StorePool::ALL.iter().map(|pool| pool.as_str()).collect();
        assert_eq!(declared, vec!["postgres"]);
    }

    /// The CPU guard's counters are scraped under the names the draft design gives, and carry no
    /// label that names a run, a pod or a person.
    #[test]
    fn the_cpu_guard_counters_have_closed_labels() {
        for (name, scraped, labels) in [
            (
                RUN_POD_CPU_GUARD_FLAGS,
                "adam_run_pod_cpu_guard_flags_total",
                &["rule", "action"][..],
            ),
            (
                RUN_POD_CPU_GUARD_SAMPLES,
                "adam_run_pod_cpu_guard_samples_total",
                &["result"][..],
            ),
            (
                RUN_POD_CPU_GUARD_STOPS,
                "adam_run_pod_cpu_guard_stops_total",
                &[][..],
            ),
        ] {
            let instrument = emitted(name).expect("emitted");
            assert_eq!(instrument.prometheus_name(), scraped);
            assert_eq!(instrument.labels, labels);
        }
    }

    #[test]
    fn a_counter_is_scraped_with_its_total_suffix() {
        let runs = emitted(RUNS).expect("the runs counter is emitted");
        assert_eq!(runs.prometheus_name(), "adam_runs_total");
        let gauge = Instrument {
            name: "adam.leases_held",
            kind: Kind::Gauge,
            unit: "",
            labels: &[],
            emitted_by: "adam-runtime",
        };
        assert_eq!(gauge.prometheus_name(), "adam_leases_held");
        // The name does not carry the unit (OTel's rule: the unit is a field), and the exporter
        // appends it: `s` is `_seconds`.
        let histogram = Instrument {
            name: "adam.step.duration",
            kind: Kind::Histogram,
            unit: "s",
            labels: &["kind", "outcome"],
            emitted_by: "adam-runtime",
        };
        assert_eq!(
            histogram.prometheus_name(),
            "adam_step_duration_seconds",
            "a histogram takes its unit as a suffix and no _total"
        );
    }
}
