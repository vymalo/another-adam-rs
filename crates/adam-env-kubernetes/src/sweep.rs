//! The CPU guard's sweep: look at every ready run pod of this worker now and then, judge it
//! ([`PodWindow`]), and flag it or stop its run.
//!
//! One sweep, every [`GuardSettings`]'s `sample` seconds:
//!
//! 1. **Finish earlier stops**: a stopped run whose cancel failed is cancelled again, and a pod it
//!    still has is deleted again.
//! 2. **Look at each ready pod** of this worker past its warm-up: read its CPU from the
//!    [`CpuSource`] (outside the pod), divide by its limit (else its request), and, only when the
//!    CPU is high, ask the pod whether a command runs (`adam-exec active-fg`, else `active` for an
//!    older image). A pod that cannot be asked counts as busy: a failure to look is never a finding.
//!    The run's last tool call is the clock `touch` keeps; a `bg-` command alone is activity only
//!    while the run called a tool inside `quiet`.
//! 3. **Act on the verdict**. R1 flags, or, with the `stop` action, **cancels the run first**
//!    ([`RunStopper`], reason [`STOP_REASON`]), marks it so no pod is made for it again, then deletes
//!    the pod. Deleting alone would not stop the run: the next command would make the pod again.
//!    R2 only warns.
//!
//! A log line carries numbers and the names the operator chose (service, namespace, pod) and the
//! run's 12-hex hash: never the run id, the person, a command, a path, a repository or a secret.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use adam_workspace::EnvError;
use async_trait::async_trait;
use k8s_openapi::api::core::v1::Pod;
use opentelemetry::KeyValue;
use tokio::time::Instant;

use crate::cluster::clip;
use crate::cpu::{CpuBudget, CpuError};
use crate::environment::{KubeEnvironment, annotation, is_ready};
use crate::guard::{Activity, Finding, Observation, PodWindow, Verdict};
use crate::names::{RUN_ID_ANNOTATION, WORKER_ANNOTATION, run_hash};
use crate::settings::{GuardAction, GuardSettings};

/// The reason a run the guard stopped is failed with (`cancelled: cpu_guard`), the one line a
/// person sees.
pub const STOP_REASON: &str = "cpu_guard";

/// How long a stop that went through is remembered after its pod is gone.
const REMEMBER_STOPS: Duration = Duration::from_secs(24 * 3600);

/// The instrumentation scope of the guard's counters.
const SCOPE: &str = "adam-env-kubernetes";

/// What cancels a run: the coder's runtime, behind a port, because the environment sits below it.
/// The reason is [`STOP_REASON`]; a run that is over already is not an error.
#[async_trait]
pub trait RunStopper: Send + Sync {
    /// Fail the run `run` with `cancelled: <reason>`.
    ///
    /// # Errors
    ///
    /// [`EnvError::Unavailable`] when the run could not be cancelled now; the guard tries again at
    /// its next sweep.
    async fn stop(&self, run: &str, reason: &str) -> Result<(), EnvError>;
}

/// What the guard keeps of a pod between two looks.
#[derive(Clone)]
pub(crate) struct Tracked {
    uid: Option<String>,
    window: PodWindow,
    /// When the guard last read the pod at or above `high_fraction`; `None` after a lower reading
    /// or one it could not take. The idle sweep spares the pod while this is fresh.
    high_at: Option<Instant>,
    /// The guard flagged the pod (R1) while it was high: it has acted, so the sweep may reap it.
    flagged: bool,
    unavailable_logged: bool,
    no_limit_logged: bool,
}

/// A stopped run.
#[derive(Clone, Copy)]
pub(crate) struct StopState {
    cancelled: bool,
    at: Instant,
}

impl crate::environment::Inner {
    /// Whether the CPU guard sees the pod `name` as busy: its last reading is at or above the
    /// guard's `high_fraction`, no older than a gap (two sample periods), and the guard has not
    /// flagged or stopped it yet. The idle sweep spares such a pod, so the guard can judge it. A
    /// guard that is off, a pod it never read and a reading it could not take are `false`: the
    /// sweep then frees the pod as before.
    pub(crate) fn guard_sees_busy(&self, name: &str) -> bool {
        let Some(guard) = self.settings.cpu_guard else {
            return false;
        };
        let fresh = guard.thresholds.sample * 2;
        self.tracked.read(|state| {
            state
                .get(name)
                .is_some_and(|t| !t.flagged && t.high_at.is_some_and(|at| at.elapsed() <= fresh))
        })
    }

    /// Whether the guard stopped `run`.
    pub(crate) fn is_stopped(&self, run: &str) -> bool {
        self.stopped.read(|state| state.contains_key(run))
    }

    /// An error when the guard stopped `run`: no pod is made for it.
    pub(crate) fn refuse_if_stopped(&self, run: &str) -> Result<(), EnvError> {
        if self.is_stopped(run) {
            return Err(EnvError::Refused(format!(
                "the run was stopped by a safety check (reason {STOP_REASON}); no run pod is made for it"
            )));
        }
        Ok(())
    }
}

fn count(name: &'static str, attributes: &[KeyValue]) {
    opentelemetry::global::meter(SCOPE)
        .u64_counter(name)
        .build()
        .add(1, attributes);
}

fn count_sample(result: &'static str) {
    count(
        adam_otel::catalogue::RUN_POD_CPU_GUARD_SAMPLES,
        &[KeyValue::new("result", result)],
    );
}

impl KubeEnvironment {
    /// Say what cancels a run. The coder calls it once, after its runtime exists; a guard whose
    /// action is `stop` and which has none flags instead. A second call is ignored.
    pub fn set_stopper(&self, stopper: Arc<dyn RunStopper>) {
        let _ = self.inner.stopper.set(stopper);
    }

    /// Run the guard's sweep in the background, for as long as the runtime lives. Ends at once when
    /// the guard is off.
    pub fn spawn_guard(&self) -> tokio::task::JoinHandle<()> {
        let environment = self.clone();
        tokio::spawn(async move { environment.guard_loop().await })
    }

    /// The guard's sweep, every `sample` seconds. Never returns while the guard is on; a failed
    /// sweep is logged.
    pub async fn guard_loop(&self) {
        let Some(guard) = self.inner.settings.cpu_guard else {
            return;
        };
        loop {
            tokio::time::sleep(guard.thresholds.sample).await;
            if let Err(e) = self.guard_sweep().await {
                tracing::warn!(error = %adam_error::report(&e), "cannot sweep the run pods for the CPU guard");
            }
        }
    }

    /// One sweep of the guard. Returns the runs it stopped in this sweep. A guard that is off makes
    /// no request.
    ///
    /// # Errors
    ///
    /// [`EnvError`] when the pods cannot be listed.
    pub async fn guard_sweep(&self) -> Result<Vec<String>, EnvError> {
        let inner = &self.inner;
        let (Some(guard), Some(cpu)) = (inner.settings.cpu_guard, inner.cpu.clone()) else {
            return Ok(Vec::new());
        };
        let pods = self.list().await?;
        self.settle_stops(&pods).await;

        let mut stopped = Vec::new();
        let mut live = HashSet::new();
        for pod in &pods {
            let (Some(run), Some(name)) = (
                annotation(pod, RUN_ID_ANNOTATION),
                pod.metadata.name.as_deref(),
            ) else {
                continue;
            };
            if annotation(pod, WORKER_ANNOTATION) != Some(inner.settings.worker.as_str())
                || pod.metadata.deletion_timestamp.is_some()
                || !is_ready(pod)
                || inner.is_stopped(run)
            {
                continue;
            }
            live.insert(name.to_owned());
            let verdict = self.look(pod, run, name, &guard, cpu.as_ref()).await;
            match verdict {
                Verdict::Flag(finding) => {
                    if guard.action == GuardAction::Stop && inner.stopper.get().is_some() {
                        self.stop_run(run, name, &finding, &guard).await;
                        stopped.push(run.to_owned());
                    } else {
                        if guard.action == GuardAction::Stop {
                            tracing::warn!(
                                "the CPU guard has nothing to cancel a run with; it only flags"
                            );
                        }
                        self.report(&finding, name, run, &guard, GuardAction::Flag);
                    }
                }
                Verdict::Warn(finding) => {
                    self.report(&finding, name, run, &guard, GuardAction::Flag);
                }
                Verdict::Warming | Verdict::Normal | Verdict::Suspect | Verdict::Unknown => {}
            }
        }
        inner
            .tracked
            .with(|state| state.retain(|name, _| live.contains(name)));
        inner.stopped.with(|state| {
            state.retain(|_, s| !s.cancelled || s.at.elapsed() < REMEMBER_STOPS);
        });
        Ok(stopped)
    }

    /// One look at one ready pod.
    async fn look(
        &self,
        pod: &Pod,
        run: &str,
        name: &str,
        guard: &GuardSettings,
        cpu: &dyn crate::cpu::CpuSource,
    ) -> Verdict {
        let inner = &self.inner;
        let uid = pod.metadata.uid.clone();
        // A pod made again (another uid) starts over, and so does a pod this sweep never saw.
        // The entry stays in the map while the pod is looked at: the idle sweep reads it.
        let mut tracked = inner
            .tracked
            .read(|state| state.get(name).cloned())
            .filter(|t| t.uid == uid)
            .unwrap_or_else(|| Tracked {
                uid,
                window: PodWindow::new(Instant::now().into_std()),
                high_at: None,
                flagged: false,
                unavailable_logged: false,
                no_limit_logged: false,
            });
        let observation = self.observe(pod, run, name, guard, cpu, &mut tracked).await;
        let verdict =
            tracked
                .window
                .judge(observation, &guard.thresholds, Instant::now().into_std());
        if matches!(verdict, Verdict::Flag(_)) {
            tracked.flagged = true;
        }
        inner
            .tracked
            .with(|state| state.insert(name.to_owned(), tracked));
        verdict
    }

    async fn observe(
        &self,
        pod: &Pod,
        run: &str,
        name: &str,
        guard: &GuardSettings,
        cpu: &dyn crate::cpu::CpuSource,
        tracked: &mut Tracked,
    ) -> Observation {
        let inner = &self.inner;
        let Some(budget) = CpuBudget::of(pod, &inner.settings.container) else {
            count_sample("no_limit");
            if !tracked.no_limit_logged {
                tracked.no_limit_logged = true;
                tracing::warn!(pod = %name, "a run pod has no CPU limit and no CPU request; the CPU guard cannot judge it");
            }
            tracked.high_at = None;
            return Observation::Unavailable;
        };
        let sample = match cpu.usage(name).await {
            Ok(Some(sample)) => sample,
            other => {
                count_sample("unavailable");
                if !tracked.unavailable_logged {
                    tracked.unavailable_logged = true;
                    let detail = match other {
                        Err(CpuError::Unavailable(why)) => clip(&why),
                        _ => "the metrics API has no numbers for the pod".to_owned(),
                    };
                    tracing::warn!(pod = %name, source = cpu.name(), %detail, "the CPU of a run pod cannot be read; the CPU guard does not judge it until it can");
                }
                tracked.high_at = None;
                return Observation::Unavailable;
            }
        };
        tracked.unavailable_logged = false;
        let fraction = budget.fraction(&sample);
        if fraction >= guard.thresholds.high_fraction {
            tracked.high_at = Some(Instant::now());
        } else {
            tracked.high_at = None;
            tracked.flagged = false;
        }
        let since_last_call = inner.idle_for(run);
        // The tools only matter when the CPU is high: no pod is asked otherwise.
        if fraction < guard.thresholds.high_fraction {
            count_sample("ok");
            return Observation::Sample {
                fraction,
                activity: Activity {
                    foreground: false,
                    since_last_call,
                },
            };
        }
        let asked = match self.busy_with(name, "active-fg").await {
            Err(_) => self.busy_with(name, "active").await,
            answered => answered,
        };
        let foreground = match asked {
            Ok(busy) => {
                count_sample("ok");
                busy
            }
            // Never stop a run on a guess.
            Err(_) => {
                count_sample("exec_failed");
                true
            }
        };
        Observation::Sample {
            fraction,
            activity: Activity {
                foreground,
                since_last_call,
            },
        }
    }

    /// The one structured line of a flag, and its count.
    fn report(
        &self,
        finding: &Finding,
        pod: &str,
        run: &str,
        guard: &GuardSettings,
        action: GuardAction,
    ) {
        let t = &guard.thresholds;
        let settings = &self.inner.settings;
        count(
            adam_otel::catalogue::RUN_POD_CPU_GUARD_FLAGS,
            &[
                KeyValue::new("rule", finding.rule.as_str()),
                KeyValue::new("action", action.as_str()),
            ],
        );
        tracing::warn!(
            event = "run_pod_flagged",
            rule = finding.rule.as_str(),
            run_hash = %run_hash(run),
            service = %settings.instance,
            namespace = %settings.namespace,
            pod = %pod,
            cpu_fraction_mean = finding.mean_fraction,
            cpu_fraction_min = finding.min_fraction,
            window_secs = finding.window.as_secs(),
            quiet_secs = finding.quiet_for.as_secs(),
            samples = finding.samples,
            thresholds = %thresholds_text(guard),
            high_fraction = t.high_fraction,
            action = action.as_str(),
            source = self.inner.cpu.as_ref().map_or("none", |c| c.name()),
            "the CPU guard flagged a run pod"
        );
    }

    /// Stop a run: cancel it, mark it so no pod is made for it, delete the pod.
    async fn stop_run(&self, run: &str, pod: &str, finding: &Finding, guard: &GuardSettings) {
        self.inner.stopped.with(|state| {
            state.insert(
                run.to_owned(),
                StopState {
                    cancelled: false,
                    at: Instant::now(),
                },
            );
        });
        count(adam_otel::catalogue::RUN_POD_CPU_GUARD_STOPS, &[]);
        let settings = &self.inner.settings;
        count(
            adam_otel::catalogue::RUN_POD_CPU_GUARD_FLAGS,
            &[
                KeyValue::new("rule", finding.rule.as_str()),
                KeyValue::new("action", "stop"),
            ],
        );
        tracing::warn!(
            event = "run_pod_stopped",
            rule = finding.rule.as_str(),
            run_hash = %run_hash(run),
            service = %settings.instance,
            namespace = %settings.namespace,
            pod = %pod,
            cpu_fraction_mean = finding.mean_fraction,
            cpu_fraction_min = finding.min_fraction,
            window_secs = finding.window.as_secs(),
            quiet_secs = finding.quiet_for.as_secs(),
            samples = finding.samples,
            thresholds = %thresholds_text(guard),
            action = "stop",
            source = self.inner.cpu.as_ref().map_or("none", |c| c.name()),
            "the CPU guard stopped a run"
        );
        self.settle(run, Some(pod)).await;
    }

    /// The part of a stop that can fail and be retried: the cancel, then the pod.
    async fn settle(&self, run: &str, pod: Option<&str>) {
        let inner = &self.inner;
        let cancelled = inner
            .stopped
            .read(|state| state.get(run).is_some_and(|s| s.cancelled));
        if !cancelled && let Some(stopper) = inner.stopper.get() {
            match stopper.stop(run, STOP_REASON).await {
                Ok(()) => inner.stopped.with(|state| {
                    if let Some(s) = state.get_mut(run) {
                        s.cancelled = true;
                    }
                }),
                Err(e) => {
                    tracing::warn!(run_hash = %run_hash(run), error = %adam_error::report(&e), "cannot cancel a run the CPU guard stopped; it is tried again");
                }
            }
        }
        if let Some(pod) = pod
            && let Err(e) = inner.delete(pod).await
        {
            tracing::warn!(run_hash = %run_hash(run), error = %adam_error::report(&e), "cannot delete the pod of a run the CPU guard stopped; it is tried again");
        }
    }

    /// Finish the stops an earlier sweep could not: the cancel, and a pod that is still there.
    async fn settle_stops(&self, pods: &[Pod]) {
        let runs: Vec<String> = self
            .inner
            .stopped
            .read(|state| state.keys().cloned().collect());
        for run in runs {
            let pod = pods
                .iter()
                .find(|p| annotation(p, RUN_ID_ANNOTATION) == Some(run.as_str()))
                .and_then(|p| p.metadata.name.as_deref());
            self.settle(&run, pod).await;
        }
    }
}

/// The effective numbers, in one field.
fn thresholds_text(guard: &GuardSettings) -> String {
    let t = &guard.thresholds;
    format!(
        "high_fraction={} quiet_secs={} sustained_secs={} sample_secs={} warmup_secs={} warn_secs={}",
        t.high_fraction,
        t.quiet.as_secs(),
        t.sustained.as_secs(),
        t.sample.as_secs(),
        t.warmup.as_secs(),
        t.warn.map_or(0, |w| w.as_secs()),
    )
}

#[cfg(test)]
mod tests {

    use adam_cell::Cell;
    use adam_error::{Classify, ErrorClass};
    use adam_workspace::{Environment, ExecSpec};

    use super::*;
    use crate::cpu::CpuSource;
    use crate::cpu::testkit::{FakeCpuSource, Reply, Scripted};
    use crate::fake::{OTHER, RUN, Steps, fixture_with_cpu, settings};
    use crate::guard::Thresholds;
    use crate::names::pod_name;

    /// The run container asks for 250m, so 95 percent of it is this.
    const BUSY: u64 = 237_500_000;
    const IDLE: u64 = 10_000_000;

    #[derive(Clone, Default)]
    struct Capture(Arc<Cell<Vec<u8>>>);

    impl std::io::Write for Capture {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.with(|state| state.extend_from_slice(buf));
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
        type Writer = Capture;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    impl Capture {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.get()).into_owned()
        }
    }

    fn capture() -> (Capture, tracing::subscriber::DefaultGuard) {
        let capture = Capture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .finish();
        (capture, tracing::subscriber::set_default(subscriber))
    }

    /// Small, on tokio's paused clock: a window of 120 ms is flagged by sweeps 30 ms apart, and two sample
    /// periods (100 ms each) are the longest pause that is not a gap.
    fn guard(action: GuardAction) -> GuardSettings {
        GuardSettings {
            thresholds: Thresholds {
                sample: Duration::from_millis(100),
                high_fraction: 0.8,
                quiet: Duration::from_millis(10),
                sustained: Duration::from_millis(120),
                warmup: Duration::ZERO,
                warn: None,
            },
            action,
        }
    }

    #[derive(Default)]
    struct Recorder {
        stopped: Cell<Vec<(String, String)>>,
        fail: Cell<u32>,
    }

    #[async_trait]
    impl RunStopper for Recorder {
        async fn stop(&self, run: &str, reason: &str) -> Result<(), EnvError> {
            if self.fail.with(|n| {
                let failing = *n > 0;
                *n = n.saturating_sub(1);
                failing
            }) {
                return Err(EnvError::Unavailable("the runtime is busy".to_owned()));
            }
            self.stopped
                .with(|s| s.push((run.to_owned(), reason.to_owned())));
            Ok(())
        }
    }

    struct Rig {
        fx: crate::fake::Fixture,
        cpu: Arc<FakeCpuSource>,
        recorder: Arc<Recorder>,
    }

    fn rig(guard: Option<GuardSettings>) -> Rig {
        let mut settings = settings();
        settings.cpu_guard = guard;
        let cpu = Arc::new(FakeCpuSource::new());
        let fx = fixture_with_cpu(settings, Some(Arc::clone(&cpu) as Arc<dyn CpuSource>));
        let recorder = Arc::new(Recorder::default());
        fx.env
            .set_stopper(Arc::clone(&recorder) as Arc<dyn RunStopper>);
        Rig { fx, cpu, recorder }
    }

    fn usage(nanocores: u64) -> Reply {
        Reply::Usage {
            nanocores,
            window_secs: 30,
        }
    }

    /// Sweep every 30 ms for `ms`; the runs stopped, in order.
    async fn sweeps(rig: &Rig, ms: u64) -> Vec<String> {
        let mut stopped = Vec::new();
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            stopped.extend(rig.fx.env.guard_sweep().await.unwrap());
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        stopped
    }

    async fn pod_for(rig: &Rig, run: &str) {
        rig.fx
            .env
            .ensure(&rig.fx.ws(run), &Steps::default())
            .await
            .unwrap();
        // The run's last tool call is long enough ago to be quiet.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_saturated_quiet_pod_is_flagged_in_flag_mode_and_the_log_holds_no_secret() {
        let (log, _guard) = capture();
        let rig = rig(Some(guard(GuardAction::Flag)));
        let ws = rig.fx.ws(RUN);
        let session = rig.fx.env.ensure(&ws, &Steps::default()).await.unwrap();
        // A command with things that must never reach a log.
        let secret = "ghp_seededsecrettoken1234";
        session
            .prepare(&ExecSpec::shell(
                format!("curl -u me@example.test:{secret} https://pool.example/seeded-path"),
                ws.path(),
            ))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        rig.fx.exec.with(|state| state.active = Some(0));
        rig.cpu.script(&pod_name(RUN), usage(BUSY));

        assert!(
            sweeps(&rig, 450).await.is_empty(),
            "flag mode stops nothing"
        );
        let text = log.text();
        let flags = text.matches("run_pod_flagged").count();
        assert!(
            (1..=4).contains(&flags),
            "one line per window: {flags}\n{text}"
        );
        for needle in [
            "rule=\"R1\"",
            "action=\"flag\"",
            &run_hash(RUN),
            "source=\"fake\"",
            "cpu_fraction_mean=0.95",
        ] {
            assert!(text.contains(needle), "{needle}\n{text}");
        }
        for forbidden in [
            RUN,
            secret,
            "me@example.test",
            "pool.example",
            "seeded-path",
            ws.path().to_str().unwrap(),
            "curl",
        ] {
            assert!(
                !text.contains(forbidden),
                "{forbidden} is in the log\n{text}"
            );
        }
        assert!(rig.recorder.stopped.read(Vec::is_empty));
        assert_eq!(
            rig.fx.pod_names(),
            [pod_name(RUN)],
            "the pod is not deleted"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_guard_that_is_off_makes_no_request() {
        let rig = rig(None);
        pod_for(&rig, RUN).await;
        let before = rig.fx.api.with(|state| state.requests.len());
        assert!(rig.fx.env.guard_sweep().await.unwrap().is_empty());
        assert_eq!(rig.fx.api.with(|state| state.requests.len()), before);
        assert_eq!(rig.cpu.reads(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_foreground_command_is_activity_however_hot_the_pod() {
        let (log, _guard) = capture();
        let rig = rig(Some(guard(GuardAction::Stop)));
        pod_for(&rig, RUN).await;
        rig.fx.exec.with(|state| state.active = Some(1));
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        assert!(sweeps(&rig, 400).await.is_empty());
        assert!(!log.text().contains("run_pod_"), "{}", log.text());
        assert_eq!(rig.fx.pod_names(), [pod_name(RUN)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_background_command_alone_does_not_hold_the_run_up() {
        let rig = rig(Some(guard(GuardAction::Stop)));
        pod_for(&rig, RUN).await;
        // One command alive, and it is a `bg-` one: `active-fg` leaves it out.
        rig.fx.exec.with(|state| {
            state.active = Some(1);
            state.background = 1;
        });
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        assert_eq!(sweeps(&rig, 450).await, [RUN.to_owned()]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_pod_that_cannot_be_asked_is_busy_and_never_stopped() {
        let rig = rig(Some(guard(GuardAction::Stop)));
        pod_for(&rig, RUN).await;
        rig.fx.exec.with(|state| state.active = None);
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        assert!(sweeps(&rig, 400).await.is_empty());
        assert_eq!(rig.fx.pod_names(), [pod_name(RUN)]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_old_image_without_active_fg_is_asked_active() {
        let rig = rig(Some(guard(GuardAction::Stop)));
        pod_for(&rig, RUN).await;
        rig.fx.exec.with(|state| {
            state.without_active_fg = true;
            state.active = Some(1);
        });
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        assert!(
            sweeps(&rig, 400).await.is_empty(),
            "every command holds the pod"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn metrics_that_cannot_be_read_never_stop_a_run() {
        let (log, _guard) = capture();
        let rig = rig(Some(guard(GuardAction::Stop)));
        pod_for(&rig, RUN).await;
        rig.fx.exec.with(|state| state.active = Some(0));
        for reply in [Reply::Unavailable, Reply::TimesOut, Reply::NoData] {
            rig.cpu.script(&pod_name(RUN), reply);
            assert!(sweeps(&rig, 300).await.is_empty());
        }
        assert!(rig.recorder.stopped.read(Vec::is_empty));
        assert_eq!(rig.fx.pod_names(), [pod_name(RUN)]);
        // Said once, not at every sweep.
        assert_eq!(
            log.text().matches("cannot be read").count(),
            1,
            "{}",
            log.text()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_cancels_the_run_deletes_the_pod_and_refuses_another() {
        let (log, _guard) = capture();
        let rig = rig(Some(guard(GuardAction::Stop)));
        let ws = rig.fx.ws(RUN);
        let session = rig.fx.env.ensure(&ws, &Steps::default()).await.unwrap();
        let secret = "ghp_seededsecrettoken1234";
        session
            .prepare(&ExecSpec::shell(format!("echo {secret}"), ws.path()))
            .unwrap();
        pod_for(&rig, OTHER).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        rig.fx.exec.with(|state| state.active = Some(0));
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        rig.cpu.script(&pod_name(OTHER), usage(IDLE));

        assert_eq!(sweeps(&rig, 450).await, [RUN.to_owned()], "stopped once");
        assert_eq!(
            rig.recorder.stopped.get(),
            [(RUN.to_owned(), "cpu_guard".to_owned())],
            "cancelled with the one reason a person sees"
        );
        assert_eq!(
            rig.fx.pod_names(),
            [pod_name(OTHER)],
            "only its pod is gone"
        );

        // The next command of the run makes no pod, and says why with a typed error.
        let error = match rig.fx.env.ensure(&ws, &Steps::default()).await {
            Err(e) => e,
            Ok(_) => panic!("a stopped run got a pod"),
        };
        assert!(matches!(error, EnvError::Refused(_)), "{error}");
        assert_eq!(error.class(), ErrorClass::Invalid);
        assert!(error.to_string().contains("cpu_guard"));
        rig.fx.env.seal(&ws).await.unwrap();
        assert_eq!(rig.fx.pod_names(), [pod_name(OTHER)]);

        // Another run of the service is untouched.
        rig.fx
            .env
            .ensure(&rig.fx.ws(OTHER), &Steps::default())
            .await
            .unwrap();

        let text = log.text();
        assert_eq!(text.matches("run_pod_stopped").count(), 1, "{text}");
        for forbidden in [RUN, secret, ws.path().to_str().unwrap()] {
            assert!(
                !text.contains(forbidden),
                "{forbidden} is in the log\n{text}"
            );
        }

        // The run is over: its janitor releases it, and the guard forgets it.
        rig.fx.env.release(RUN).await.unwrap();
        rig.fx.env.ensure(&ws, &Steps::default()).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancel_that_failed_is_tried_again_at_the_next_sweep() {
        let rig = rig(Some(guard(GuardAction::Stop)));
        pod_for(&rig, RUN).await;
        rig.fx.exec.with(|state| state.active = Some(0));
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        rig.recorder.fail.with(|n| *n = 2);
        sweeps(&rig, 600).await;
        assert_eq!(
            rig.recorder.stopped.get(),
            [(RUN.to_owned(), "cpu_guard".to_owned())],
            "cancelled once it could be, and only once"
        );
        assert!(rig.fx.pod_names().is_empty());
        assert!(rig.fx.env.inner.is_stopped(RUN));
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_stopper_the_stop_action_only_flags() {
        let (log, _guard) = capture();
        let mut settings = settings();
        settings.cpu_guard = Some(guard(GuardAction::Stop));
        let cpu = Arc::new(FakeCpuSource::new());
        let fx = fixture_with_cpu(settings, Some(Arc::clone(&cpu) as Arc<dyn CpuSource>));
        fx.env.ensure(&fx.ws(RUN), &Steps::default()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        fx.exec.with(|state| state.active = Some(0));
        cpu.script(&pod_name(RUN), usage(BUSY));
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            assert!(fx.env.guard_sweep().await.unwrap().is_empty());
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(log.text().contains("run_pod_flagged"));
        assert_eq!(fx.pod_names(), [pod_name(RUN)]);
    }

    // ----- the idle sweep and the guard --------------------------------------------------------

    /// A rig whose idle sweep deletes a pod no command used for 30 ms.
    fn rig_idle(guard: GuardSettings) -> Rig {
        let mut settings = settings();
        settings.cpu_guard = Some(guard);
        settings.idle = Some(Duration::from_millis(30));
        let cpu = Arc::new(FakeCpuSource::new());
        let fx = fixture_with_cpu(settings, Some(Arc::clone(&cpu) as Arc<dyn CpuSource>));
        let recorder = Arc::new(Recorder::default());
        fx.env
            .set_stopper(Arc::clone(&recorder) as Arc<dyn RunStopper>);
        fx.exec.with(|state| state.active = Some(0));
        Rig { fx, cpu, recorder }
    }

    /// Let the pod be idle for longer than the idle timeout.
    async fn go_idle() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_pod_the_guard_reads_as_busy_is_spared_by_the_idle_sweep() {
        let rig = rig_idle(guard(GuardAction::Flag));
        pod_for(&rig, RUN).await;
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        go_idle().await;
        rig.fx.env.guard_sweep().await.unwrap();
        assert!(rig.fx.env.reap_idle().await.unwrap().is_empty());
        assert_eq!(rig.fx.pod_names(), [pod_name(RUN)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_quiet_pod_is_reaped_as_before() {
        let rig = rig_idle(guard(GuardAction::Flag));
        pod_for(&rig, RUN).await;
        rig.cpu.script(&pod_name(RUN), usage(IDLE));
        go_idle().await;
        rig.fx.env.guard_sweep().await.unwrap();
        assert_eq!(rig.fx.env.reap_idle().await.unwrap(), [RUN.to_owned()]);
        assert!(rig.fx.pod_names().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_pod_that_was_busy_and_then_quiet_is_reaped() {
        let rig = rig_idle(guard(GuardAction::Flag));
        pod_for(&rig, RUN).await;
        go_idle().await;
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        rig.fx.env.guard_sweep().await.unwrap();
        assert!(rig.fx.env.reap_idle().await.unwrap().is_empty());
        rig.cpu.script(&pod_name(RUN), usage(IDLE));
        rig.fx.env.guard_sweep().await.unwrap();
        assert_eq!(rig.fx.env.reap_idle().await.unwrap(), [RUN.to_owned()]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_busy_reading_that_is_old_or_gone_does_not_spare_the_pod() {
        let rig = rig_idle(guard(GuardAction::Flag));
        pod_for(&rig, RUN).await;
        go_idle().await;
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        rig.fx.env.guard_sweep().await.unwrap();
        // The guard has not read the pod for more than two sample periods (200 ms here).
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(rig.fx.env.reap_idle().await.unwrap(), [RUN.to_owned()]);
    }

    #[tokio::test(start_paused = true)]
    async fn metrics_that_cannot_be_read_leave_the_pod_to_the_idle_sweep() {
        for reply in [Reply::Unavailable, Reply::TimesOut, Reply::NoData] {
            let rig = rig_idle(guard(GuardAction::Flag));
            pod_for(&rig, RUN).await;
            go_idle().await;
            // Busy once, then unreadable: the last busy reading is dropped.
            rig.cpu.script(&pod_name(RUN), usage(BUSY));
            rig.fx.env.guard_sweep().await.unwrap();
            rig.cpu.script(&pod_name(RUN), reply);
            rig.fx.env.guard_sweep().await.unwrap();
            assert_eq!(rig.fx.env.reap_idle().await.unwrap(), [RUN.to_owned()]);
        }
        // A guard that is off spares nothing either.
        let mut settings = settings();
        settings.idle = Some(Duration::from_millis(30));
        let fx = fixture_with_cpu(settings, None);
        fx.env.ensure(&fx.ws(RUN), &Steps::default()).await.unwrap();
        fx.exec.with(|state| state.active = Some(0));
        go_idle().await;
        assert_eq!(fx.env.reap_idle().await.unwrap(), [RUN.to_owned()]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_guard_still_flags_a_spared_pod_and_then_the_sweep_may_reap_it() {
        let (log, _guard) = capture();
        let rig = rig_idle(guard(GuardAction::Flag));
        pod_for(&rig, RUN).await;
        rig.cpu.script(&pod_name(RUN), usage(BUSY));
        go_idle().await;
        // Past the idle timeout, well inside the guard's 120 ms window: spared at every sweep.
        for _ in 0..2 {
            rig.fx.env.guard_sweep().await.unwrap();
            assert!(rig.fx.env.reap_idle().await.unwrap().is_empty());
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(!log.text().contains("run_pod_flagged"), "{}", log.text());
        // The window closes: the guard flags the pod, and the sweep may then reap it.
        let mut reaped = Vec::new();
        for _ in 0..30 {
            rig.fx.env.guard_sweep().await.unwrap();
            reaped = rig.fx.env.reap_idle().await.unwrap();
            if !reaped.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        let text = log.text();
        assert!(text.contains("run_pod_flagged"), "{text}");
        assert_eq!(reaped, [RUN.to_owned()], "{text}");
    }

    #[test]
    fn the_counters_exist_in_the_catalogue_under_the_names_the_sweep_uses() {
        use adam_otel::catalogue::{
            RUN_POD_CPU_GUARD_FLAGS, RUN_POD_CPU_GUARD_SAMPLES, RUN_POD_CPU_GUARD_STOPS, emitted,
        };
        for name in [
            RUN_POD_CPU_GUARD_FLAGS,
            RUN_POD_CPU_GUARD_SAMPLES,
            RUN_POD_CPU_GUARD_STOPS,
        ] {
            assert!(emitted(name).is_some(), "{name}");
        }
    }
}
