//! The store's pool numbers as instruments (ANR-1536).
//!
//! Off with the rest: the gauges are built from the global meter, which answers a no-op meter in a
//! process where `adam_otel::init` found no endpoint (ADR 0075), so a deployment without one pays
//! nothing. They carry **one label**, `pool`, whose values are the closed
//! [`StorePool`](adam_otel::labels::StorePool) set — the adapter's name, never a run, a statement or
//! a person.
//!
//! This is not [`crate::metrics`]: that renders the admission pools as Prometheus text for a
//! listener to serve, while these are OTel instruments the exporter carries.
//!
//! `PoolNumbers::timed_out` is deliberately **not** emitted. The one adapter that answers today
//! reports it zero-by-design (deadpool counts neither refusals nor timeouts), and a confident zero
//! is worse than a missing series — the same rule the port itself states.

use adam_core::PoolNumbers;
use adam_otel::labels::StorePool;
use opentelemetry::KeyValue;
use opentelemetry::metrics::Meter;

/// The instrumentation scope of this crate's instruments.
pub const SCOPE: &str = "adam-service";

/// The gauge of the connections a store's pool holds open right now.
///
/// The name is the catalogue's ([`adam_otel::catalogue::STORE_POOL_OPEN`]), so the dashboards'
/// test and the instrument cannot drift apart.
pub use adam_otel::catalogue::STORE_POOL_OPEN;

/// The gauge of the connections a store's pool has idle and ready to hand out.
pub use adam_otel::catalogue::STORE_POOL_IDLE;

/// The gauge of the ceiling a store's pool enforces, when it has one.
pub use adam_otel::catalogue::STORE_POOL_MAX;

/// Records a store's pool numbers under `pool`'s label.
///
/// The meter is a parameter so that a test can hand in one from an in-memory exporter; the caller
/// passes the process's ([`opentelemetry::global::meter`]).
///
/// `max` is recorded only when the adapter reports a ceiling: a pool without one emits nothing
/// rather than a zero that would read as "no connections allowed".
pub fn record_pool(meter: &Meter, pool: StorePool, numbers: &PoolNumbers) {
    let labels = [KeyValue::new("pool", pool.as_str())];
    meter
        .u64_gauge(STORE_POOL_OPEN)
        .build()
        .record(numbers.open, &labels);
    meter
        .u64_gauge(STORE_POOL_IDLE)
        .build()
        .record(numbers.idle, &labels);
    if let Some(max) = numbers.max {
        meter.u64_gauge(STORE_POOL_MAX).build().record(max, &labels);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry::metrics::MeterProvider as _;
    use opentelemetry_sdk::metrics::InMemoryMetricExporter;
    use opentelemetry_sdk::metrics::periodic_reader_with_async_runtime::PeriodicReader;
    use opentelemetry_sdk::metrics::{SdkMeterProvider, data};
    use opentelemetry_sdk::runtime;

    /// One finished series: the instrument's name, its attributes and its value.
    type Series = (String, Vec<(String, String)>, u64);

    /// Every series of a finished batch.
    fn series(exporter: &InMemoryMetricExporter) -> Vec<Series> {
        let mut out = Vec::new();
        for resource in exporter.get_finished_metrics().expect("metrics") {
            for scope in resource.scope_metrics() {
                for metric in scope.metrics() {
                    let name = metric.name().to_owned();
                    let data = match metric.data() {
                        data::AggregatedMetrics::U64(data::MetricData::Gauge(gauge)) => gauge,
                        other => panic!("{name} is not a u64 gauge: {other:?}"),
                    };
                    for point in data.data_points() {
                        let attributes: Vec<(String, String)> = point
                            .attributes()
                            .map(|a| (a.key.as_str().to_owned(), a.value.to_string()))
                            .collect();
                        out.push((name.clone(), attributes, point.value()));
                    }
                }
            }
        }
        out
    }

    /// The decisive test: the numbers are reported and each series carries **exactly** the `pool`
    /// label with the adapter's name — the assertion that fails the moment a label is added (a run
    /// id, an agent name) or dropped.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_pool_series_carry_exactly_the_pool_label() {
        let exporter = InMemoryMetricExporter::default();
        let reader = PeriodicReader::builder(exporter.clone(), runtime::Tokio).build();
        let provider = SdkMeterProvider::builder().with_reader(reader).build();
        let meter = provider.meter(SCOPE);

        record_pool(
            &meter,
            StorePool::Postgres,
            &PoolNumbers {
                open: 5,
                idle: 3,
                max: Some(16),
                timed_out: 0,
            },
        );
        provider.force_flush().expect("flush");

        let mut series = series(&exporter);
        series.sort_by(|a, b| a.0.cmp(&b.0));
        let expected = [
            (STORE_POOL_IDLE, 3),
            (STORE_POOL_MAX, 16),
            (STORE_POOL_OPEN, 5),
        ];
        assert_eq!(series.len(), expected.len(), "{series:?}");
        for (actual, (name, value)) in series.iter().zip(expected) {
            assert_eq!(actual.0, name);
            assert_eq!(
                actual.1,
                vec![("pool".to_owned(), "postgres".to_owned())],
                "{name} must carry exactly the pool label"
            );
            assert_eq!(actual.2, value, "{name}");
        }
    }

    /// A pool without a ceiling emits no `max` series: a zero would read as "no connections
    /// allowed", which is not what a missing ceiling means.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pool_without_a_ceiling_emits_no_max_series() {
        let exporter = InMemoryMetricExporter::default();
        let reader = PeriodicReader::builder(exporter.clone(), runtime::Tokio).build();
        let provider = SdkMeterProvider::builder().with_reader(reader).build();
        let meter = provider.meter(SCOPE);

        record_pool(
            &meter,
            StorePool::Postgres,
            &PoolNumbers {
                open: 1,
                idle: 1,
                max: None,
                timed_out: 0,
            },
        );
        provider.force_flush().expect("flush");

        let names: Vec<String> = series(&exporter).into_iter().map(|s| s.0).collect();
        assert!(names.contains(&STORE_POOL_OPEN.to_owned()), "{names:?}");
        assert!(names.contains(&STORE_POOL_IDLE.to_owned()), "{names:?}");
        assert!(
            !names.contains(&STORE_POOL_MAX.to_owned()),
            "a pool with no ceiling must not report a max: {names:?}"
        );
    }
}
