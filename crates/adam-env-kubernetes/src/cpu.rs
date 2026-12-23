//! How much CPU a run pod uses, read from outside the pod: the [`CpuSource`] port and its metrics-API
//! adapter.
//!
//! The CPU guard (see [`crate::guard`]) judges a pod from numbers a process **in** the pod cannot
//! write, so the default source is the cluster's metrics API (`metrics.k8s.io`, served by
//! metrics-server), read by the coder. A source says what the pod used over a window; the pod's
//! limit (or request) turns that into a fraction ([`CpuBudget`]).
//!
//! Three answers, never mixed up:
//!
//! * `Ok(Some(sample))`: the pod used this much;
//! * `Ok(None)`: the source has no numbers for the pod yet (a pod that just started, or an API that
//!   does not serve the group). Not an error, and not a reason to judge anything;
//! * `Err(CpuError::Unavailable)`: the read failed (the API is down, refused, or did not answer in
//!   time). It is transient, and the guard never stops a run on it.

use std::time::{Duration, Instant};

use adam_error::{Classify, ErrorClass};
use async_trait::async_trait;
use k8s_openapi::api::core::v1::Pod;
use kube::Client;

use crate::cluster::{clip, is_not_found};
use crate::quantity;

/// How long one read of the metrics API may take.
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// What a pod used over a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuSample {
    /// The CPU used, in billionths of a core, averaged over the window.
    pub nanocores: u64,
    /// How long the window is, in seconds (`0` when the source does not say).
    pub window_secs: u64,
    /// When this process read the sample.
    pub at: Instant,
}

/// The CPU of a pod could not be read now.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CpuError {
    /// The source did not answer, or refused. The text is the source's own, cut short; it holds
    /// no secret (the API server never echoes one).
    #[error("the CPU use of a run pod cannot be read now: {0}")]
    Unavailable(String),
}

impl Classify for CpuError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Transient
    }
}

/// Where the CPU use of a run pod comes from. Swapped at build time: the metrics API is the
/// default, and a source that reads the pod's own cgroup could be another (it is weaker: a process
/// in the pod can fake what it reads).
#[async_trait]
pub trait CpuSource: Send + Sync {
    /// The name of the source in a log or a metric: `metrics-api`.
    fn name(&self) -> &'static str;

    /// What `pod` used over the source's latest window.
    ///
    /// # Errors
    ///
    /// [`CpuError::Unavailable`] when the source could not be read. A pod the source has no numbers
    /// for is `Ok(None)`.
    async fn usage(&self, pod: &str) -> Result<Option<CpuSample>, CpuError>;
}

/// What a pod may use: the limit of the run container, or its request when it has no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuBudget {
    /// In billionths of a core; never zero.
    nanocores: u64,
    /// Whether it is the container's limit (`false`: its request).
    limit: bool,
}

impl CpuBudget {
    /// The budget of the container `container` of `pod`: its CPU limit, else its CPU request.
    /// `None` when it has neither (or a zero, or one that is not a quantity): the guard cannot
    /// judge that pod.
    pub fn of(pod: &Pod, container: &str) -> Option<Self> {
        let resources = pod
            .spec
            .as_ref()?
            .containers
            .iter()
            .find(|c| c.name == container)?
            .resources
            .as_ref()?;
        let read = |map: &Option<
            std::collections::BTreeMap<
                String,
                k8s_openapi::apimachinery::pkg::api::resource::Quantity,
            >,
        >| {
            map.as_ref()
                .and_then(|m| m.get("cpu"))
                .and_then(|q| quantity::cpu_nanos(&q.0))
                .filter(|n| *n > 0)
        };
        if let Some(nanocores) = read(&resources.limits) {
            return Some(Self {
                nanocores,
                limit: true,
            });
        }
        read(&resources.requests).map(|nanocores| Self {
            nanocores,
            limit: false,
        })
    }

    /// A budget of `nanocores`, taken as a limit.
    pub fn limit(nanocores: u64) -> Option<Self> {
        (nanocores > 0).then_some(Self {
            nanocores,
            limit: true,
        })
    }

    /// The budget in billionths of a core.
    pub fn nanocores(self) -> u64 {
        self.nanocores
    }

    /// Whether the budget is the container's limit (`false`: its request).
    pub fn is_limit(self) -> bool {
        self.limit
    }

    /// What `sample` used, as a fraction of the budget: `1.0` is all of it.
    #[allow(clippy::cast_precision_loss)]
    pub fn fraction(self, sample: &CpuSample) -> f64 {
        sample.nanocores as f64 / self.nanocores as f64
    }
}

/// [`CpuSource`] over the metrics API: `GET /apis/metrics.k8s.io/v1beta1/namespaces/<ns>/pods/<pod>`,
/// the usage of the run container.
///
/// The coder's account needs `get` on `pods` of `metrics.k8s.io` (the chart's Role grants it with
/// the guard). A cluster with no metrics-server answers `404` for the whole group, which reads as
/// "no numbers" (`Ok(None)`): the guard counts it and judges nothing.
#[derive(Clone)]
pub struct MetricsApiSource {
    client: Client,
    namespace: String,
    container: String,
    timeout: Duration,
}

impl MetricsApiSource {
    /// A source for the pods of `namespace`, reading the usage of `container`.
    pub fn new(client: Client, namespace: impl Into<String>, container: impl Into<String>) -> Self {
        Self {
            client,
            namespace: namespace.into(),
            container: container.into(),
            timeout: READ_TIMEOUT,
        }
    }

    /// The same with another read timeout (tests).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl std::fmt::Debug for MetricsApiSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetricsApiSource")
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

/// Whether `text` can be one segment of a URL path as it is: a Kubernetes name.
fn is_path_segment(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

#[async_trait]
impl CpuSource for MetricsApiSource {
    fn name(&self) -> &'static str {
        "metrics-api"
    }

    async fn usage(&self, pod: &str) -> Result<Option<CpuSample>, CpuError> {
        if !is_path_segment(pod) || !is_path_segment(&self.namespace) {
            return Err(CpuError::Unavailable(
                "the namespace or the pod is not a name".to_owned(),
            ));
        }
        let path = format!(
            "/apis/metrics.k8s.io/v1beta1/namespaces/{}/pods/{pod}",
            self.namespace
        );
        let request = http::Request::get(path)
            .body(Vec::new())
            .map_err(|e| CpuError::Unavailable(clip(&e.to_string())))?;
        let read = tokio::time::timeout(self.timeout, self.client.request_text(request)).await;
        match read {
            Err(_) => Err(CpuError::Unavailable(format!(
                "no answer in {} s",
                self.timeout.as_secs()
            ))),
            Ok(Err(e)) if is_not_found(&e) => Ok(None),
            Ok(Err(kube::Error::Api(status))) => Err(CpuError::Unavailable(format!(
                "the metrics API answered {}: {}",
                status.code,
                clip(&status.message)
            ))),
            Ok(Err(e)) => Err(CpuError::Unavailable(clip(&e.to_string()))),
            Ok(Ok(body)) => parse_pod_metrics(&body, &self.container, Instant::now()),
        }
    }
}

/// The usage of `container` in a `PodMetrics` answer.
///
/// `Ok(None)` when the answer has no entry for the container yet. An answer that is not a
/// `PodMetrics`, or whose CPU is not a quantity, is [`CpuError::Unavailable`]: it is not numbers
/// to judge from.
///
/// # Errors
///
/// [`CpuError::Unavailable`] as above.
pub fn parse_pod_metrics(
    body: &str,
    container: &str,
    at: Instant,
) -> Result<Option<CpuSample>, CpuError> {
    let bad = |what: &str| CpuError::Unavailable(format!("the metrics API's answer {what}"));
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| bad("is not JSON"))?;
    if value.get("kind").and_then(|k| k.as_str()) != Some("PodMetrics") {
        return Err(bad("is not a PodMetrics"));
    }
    let Some(entry) = value
        .get("containers")
        .and_then(|c| c.as_array())
        .and_then(|all| {
            all.iter()
                .find(|c| c.get("name").and_then(|n| n.as_str()) == Some(container))
        })
    else {
        return Ok(None);
    };
    let cpu = entry
        .get("usage")
        .and_then(|u| u.get("cpu"))
        .and_then(|c| c.as_str())
        .ok_or_else(|| bad("has no CPU usage for the container"))?;
    let nanocores =
        quantity::cpu_nanos(cpu).ok_or_else(|| bad("has a CPU that is not a quantity"))?;
    let window_secs = value
        .get("window")
        .and_then(|w| w.as_str())
        .and_then(window_secs)
        .unwrap_or(0);
    Ok(Some(CpuSample {
        nanocores,
        window_secs,
        at,
    }))
}

/// `"15.5s"`, `"30s"`, `"1m0s"` as whole seconds, rounded up.
fn window_secs(text: &str) -> Option<u64> {
    let mut total = 0.0_f64;
    let mut number = String::new();
    let mut seen = false;
    for c in text.chars() {
        if c.is_ascii_digit() || c == '.' {
            number.push(c);
            continue;
        }
        let value: f64 = number.parse().ok()?;
        number.clear();
        total += match c {
            'h' => value * 3600.0,
            'm' => value * 60.0,
            's' => value,
            _ => return None,
        };
        seen = true;
    }
    if !seen || !number.is_empty() || !total.is_finite() || total < 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(total.ceil() as u64)
}

/// A fake [`CpuSource`] and the suite every source passes.
#[cfg(any(test, feature = "test-util"))]
pub mod testkit {
    #![allow(clippy::expect_used)]

    use std::collections::BTreeMap;

    use adam_cell::Cell;

    use super::{CpuError, CpuSample, CpuSource, Instant, async_trait};

    /// What a scripted source answers for a pod.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Reply {
        /// The pod used this many billionths of a core over this many seconds.
        Usage {
            /// Billionths of a core.
            nanocores: u64,
            /// The window, in seconds.
            window_secs: u64,
        },
        /// No numbers for the pod yet.
        NoData,
        /// The read fails.
        Unavailable,
        /// The read does not answer in time.
        TimesOut,
    }

    /// A [`CpuSource`] a test can script, pod by pod. A pod it was told nothing about has no data.
    pub trait Scripted: CpuSource {
        /// What the source answers for `pod` from now on.
        fn script(&self, pod: &str, reply: Reply);
    }

    /// The fake: answers what it was told, and counts the reads.
    #[derive(Default)]
    pub struct FakeCpuSource {
        replies: Cell<BTreeMap<String, Reply>>,
        reads: Cell<u64>,
    }

    impl FakeCpuSource {
        /// A source that knows nothing.
        pub fn new() -> Self {
            Self::default()
        }

        /// How many reads were made.
        pub fn reads(&self) -> u64 {
            self.reads.read(|n| *n)
        }
    }

    impl Scripted for FakeCpuSource {
        fn script(&self, pod: &str, reply: Reply) {
            self.replies.with(|m| m.insert(pod.to_owned(), reply));
        }
    }

    #[async_trait]
    impl CpuSource for FakeCpuSource {
        fn name(&self) -> &'static str {
            "fake"
        }

        async fn usage(&self, pod: &str) -> Result<Option<CpuSample>, CpuError> {
            self.reads.with(|n| *n += 1);
            let reply = self
                .replies
                .read(|m| m.get(pod).cloned())
                .unwrap_or(Reply::NoData);
            match reply {
                Reply::Usage {
                    nanocores,
                    window_secs,
                } => Ok(Some(CpuSample {
                    nanocores,
                    window_secs,
                    at: Instant::now(),
                })),
                Reply::NoData => Ok(None),
                Reply::Unavailable => Err(CpuError::Unavailable("the source is down".to_owned())),
                Reply::TimesOut => Err(CpuError::Unavailable("no answer in time".to_owned())),
            }
        }
    }

    /// The suite every [`CpuSource`] passes: what a source says for a pod it has numbers for, for
    /// one it has none for, and for a read that fails or times out.
    ///
    /// # Panics
    ///
    /// When the source breaks the contract.
    pub async fn conformance<S: Scripted>(source: &S) {
        source.script(
            "busy",
            Reply::Usage {
                nanocores: 1_500_000_000,
                window_secs: 30,
            },
        );
        let sample = source
            .usage("busy")
            .await
            .expect("a pod with numbers is readable")
            .expect("and has a sample");
        assert_eq!(sample.nanocores, 1_500_000_000);
        assert_eq!(sample.window_secs, 30);

        source.script("fresh", Reply::NoData);
        assert_eq!(
            source.usage("fresh").await,
            Ok(None),
            "a pod with no numbers yet is Ok(None), not an error"
        );
        assert_eq!(
            source.usage("never-heard-of").await,
            Ok(None),
            "a pod the source knows nothing of is Ok(None)"
        );

        for reply in [Reply::Unavailable, Reply::TimesOut] {
            source.script("down", reply);
            let error = source
                .usage("down")
                .await
                .expect_err("a read that fails is unavailable");
            assert!(matches!(error, CpuError::Unavailable(_)));
            assert_eq!(
                adam_error::Classify::class(&error),
                adam_error::ErrorClass::Transient
            );
        }

        // A script is replaced, not accumulated.
        source.script("busy", Reply::NoData);
        assert_eq!(source.usage("busy").await, Ok(None));
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::{FakeCpuSource, Reply, Scripted, conformance};
    use super::*;
    use adam_cell::Cell;
    use http::{Response, StatusCode};
    use kube::client::Body;
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use tower_test::mock;

    fn pod_metrics(containers: &[(&str, &str)], window: &str) -> String {
        serde_json::json!({
            "kind": "PodMetrics", "apiVersion": "metrics.k8s.io/v1beta1",
            "metadata": {"name": "adam-run-x", "namespace": "coder"},
            "timestamp": "2026-12-15T10:00:00Z", "window": window,
            "containers": containers.iter().map(|(name, cpu)| serde_json::json!({
                "name": name, "usage": {"cpu": cpu, "memory": "10Mi"}
            })).collect::<Vec<_>>(),
        })
        .to_string()
    }

    #[test]
    fn the_quantities_of_the_metrics_api_are_read() {
        let at = Instant::now();
        for (cpu, nanos) in [
            ("123456789n", 123_456_789),
            ("250u", 250_000),
            ("15m", 15_000_000),
            ("2", 2_000_000_000),
            ("1.5", 1_500_000_000),
            ("0", 0),
        ] {
            let sample = parse_pod_metrics(&pod_metrics(&[("run", cpu)], "15s"), "run", at)
                .unwrap()
                .unwrap();
            assert_eq!(sample.nanocores, nanos, "{cpu}");
            assert_eq!(sample.window_secs, 15);
        }
    }

    #[test]
    fn the_window_is_read_and_rounded_up() {
        assert_eq!(window_secs("15s"), Some(15));
        assert_eq!(window_secs("15.5s"), Some(16));
        assert_eq!(window_secs("1m30s"), Some(90));
        assert_eq!(window_secs(""), None);
        assert_eq!(window_secs("15"), None);
        assert_eq!(window_secs("fast"), None);
    }

    #[test]
    fn only_the_run_container_counts_and_a_missing_one_is_no_data() {
        let body = pod_metrics(&[("sidecar", "900m"), ("run", "100m")], "30s");
        let sample = parse_pod_metrics(&body, "run", Instant::now())
            .unwrap()
            .unwrap();
        assert_eq!(sample.nanocores, 100_000_000);
        assert_eq!(parse_pod_metrics(&body, "other", Instant::now()), Ok(None));
        assert_eq!(
            parse_pod_metrics(&pod_metrics(&[], "30s"), "run", Instant::now()),
            Ok(None)
        );
    }

    #[test]
    fn an_answer_that_is_not_numbers_is_unavailable() {
        for body in [
            "",
            "not json",
            r#"{"kind":"Status","status":"Failure"}"#,
            r#"{"kind":"PodMetrics","containers":[{"name":"run"}]}"#,
            r#"{"kind":"PodMetrics","containers":[{"name":"run","usage":{"cpu":"lots"}}]}"#,
            r#"{"kind":"PodMetrics","containers":[{"name":"run","usage":{"cpu":"-1"}}]}"#,
        ] {
            assert!(
                matches!(
                    parse_pod_metrics(body, "run", Instant::now()),
                    Err(CpuError::Unavailable(_))
                ),
                "{body:?}"
            );
        }
    }

    fn pod_with(limits: Option<&str>, requests: Option<&str>) -> Pod {
        let resources = |cpu: Option<&str>| {
            cpu.map(|cpu| {
                BTreeMap::from([(
                    "cpu".to_owned(),
                    k8s_openapi::apimachinery::pkg::api::resource::Quantity(cpu.to_owned()),
                )])
            })
        };
        Pod {
            spec: Some(k8s_openapi::api::core::v1::PodSpec {
                containers: vec![k8s_openapi::api::core::v1::Container {
                    name: "run".to_owned(),
                    resources: Some(k8s_openapi::api::core::v1::ResourceRequirements {
                        limits: resources(limits),
                        requests: resources(requests),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Pod::default()
        }
    }

    fn sample(nanocores: u64) -> CpuSample {
        CpuSample {
            nanocores,
            window_secs: 30,
            at: Instant::now(),
        }
    }

    #[test]
    fn the_budget_is_the_limit_then_the_request_and_otherwise_none() {
        let both = CpuBudget::of(&pod_with(Some("2"), Some("250m")), "run").unwrap();
        assert!(both.is_limit());
        assert_eq!(both.nanocores(), 2_000_000_000);
        assert!((both.fraction(&sample(1_600_000_000)) - 0.8).abs() < 1e-9);

        let request = CpuBudget::of(&pod_with(None, Some("250m")), "run").unwrap();
        assert!(!request.is_limit());
        assert!((request.fraction(&sample(200_000_000)) - 0.8).abs() < 1e-9);

        assert_eq!(CpuBudget::of(&pod_with(None, None), "run"), None);
        assert_eq!(CpuBudget::of(&pod_with(Some("0"), None), "run"), None);
        assert_eq!(CpuBudget::of(&pod_with(Some("lots"), None), "run"), None);
        assert_eq!(CpuBudget::of(&pod_with(Some("1"), None), "other"), None);
        assert_eq!(CpuBudget::of(&Pod::default(), "run"), None);
        assert_eq!(CpuBudget::limit(0), None);
    }

    /// The metrics API behind a real [`kube::Client`]: paths and answers go through kube's own
    /// request builders, as the fake API server of `fake.rs` does.
    struct MetricsHarness {
        source: MetricsApiSource,
        replies: Arc<Cell<BTreeMap<String, Reply>>>,
        paths: Arc<Cell<Vec<String>>>,
    }

    fn harness() -> MetricsHarness {
        let replies: Arc<Cell<BTreeMap<String, Reply>>> = Arc::default();
        let paths: Arc<Cell<Vec<String>>> = Arc::default();
        let (service, mut handle) = mock::pair::<http::Request<Body>, Response<Body>>();
        let (served, seen) = (Arc::clone(&replies), Arc::clone(&paths));
        tokio::spawn(async move {
            while let Some((request, send)) = handle.next_request().await {
                let path = request.uri().path().to_owned();
                seen.with(|p| p.push(format!("{} {path}", request.method())));
                let pod = path.rsplit('/').next().unwrap_or_default().to_owned();
                let reply = served
                    .read(|m| m.get(&pod).cloned())
                    .unwrap_or(Reply::NoData);
                let respond = |code: StatusCode, body: String| {
                    Response::builder()
                        .status(code)
                        .header("content-type", "application/json")
                        .body(Body::from(body.into_bytes()))
                        .unwrap()
                };
                let failure = |code: u16| {
                    respond(
                        StatusCode::from_u16(code).unwrap(),
                        serde_json::json!({
                            "kind": "Status", "apiVersion": "v1", "status": "Failure",
                            "message": "no", "reason": "x", "code": code
                        })
                        .to_string(),
                    )
                };
                match reply {
                    Reply::Usage {
                        nanocores,
                        window_secs,
                    } => send.send_response(respond(
                        StatusCode::OK,
                        pod_metrics(
                            &[("run", &format!("{nanocores}n"))],
                            &format!("{window_secs}s"),
                        ),
                    )),
                    Reply::NoData => send.send_response(failure(404)),
                    Reply::Unavailable => send.send_response(failure(503)),
                    // Never answered: the source's own timeout ends the read.
                    Reply::TimesOut => std::mem::forget(send),
                }
            }
        });
        MetricsHarness {
            source: MetricsApiSource::new(Client::new(service, "coder"), "coder", "run")
                .with_timeout(Duration::from_millis(100)),
            replies,
            paths,
        }
    }

    impl Scripted for MetricsHarness {
        fn script(&self, pod: &str, reply: Reply) {
            self.replies.with(|m| m.insert(pod.to_owned(), reply));
        }
    }

    #[async_trait]
    impl CpuSource for MetricsHarness {
        fn name(&self) -> &'static str {
            self.source.name()
        }
        async fn usage(&self, pod: &str) -> Result<Option<CpuSample>, CpuError> {
            self.source.usage(pod).await
        }
    }

    #[tokio::test]
    async fn the_fake_passes_the_suite() {
        conformance(&FakeCpuSource::new()).await;
    }

    #[tokio::test(start_paused = true)]
    async fn the_metrics_api_adapter_passes_the_suite() {
        let harness = harness();
        conformance(&harness).await;
        let paths = harness.paths.read(Clone::clone);
        assert!(
            paths
                .iter()
                .all(|p| p.starts_with("GET /apis/metrics.k8s.io/v1beta1/namespaces/coder/pods/")),
            "{paths:?}"
        );
    }

    #[tokio::test]
    async fn a_pod_name_that_is_not_a_name_is_never_sent() {
        let harness = harness();
        for bad in ["", "a/b", "a?x=1", "../x", "a b"] {
            assert!(matches!(
                harness.source.usage(bad).await,
                Err(CpuError::Unavailable(_))
            ));
        }
        assert!(harness.paths.read(Vec::is_empty));
    }
}
