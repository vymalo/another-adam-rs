//! The service, composed: a runtime (workers) and an A2A backend over one store.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use adam_a2a::{A2aServer, AgentCardConfig, AuthConfig, ServerOptions};
use adam_a2a_runtime::{InboundFn, RuntimeTaskBackend};
use adam_core::ClaimScope;
use adam_runtime::{
    BroadcastSink, DynEventSink, DynNotifier, Runtime, RuntimeBuilder, RuntimeError,
};
use axum::Router;

/// How the runtime that advances runs is set up.
#[derive(Debug, Clone)]
pub struct RuntimeOptions {
    /// Lease identity; unique per process. `None`: random. With
    /// [`ClaimScope::Pinned`] it is also the run owner, so it must be stable across restarts.
    pub worker_id: Option<String>,
    /// Whose runs the worker claims: any run (default), or only its own
    /// ([`ClaimScope::Pinned`], for the `affinity` and `isolated` placements).
    pub claim_scope: ClaimScope,
    /// Runs advanced at the same time by this process.
    pub concurrency: usize,
    /// How long a claimed run stays leased without renewal.
    pub lease_ttl: Duration,
    /// How often an idle worker polls for due runs.
    pub poll_interval: Duration,
    /// How often a step's cancel watch re-reads the run it is stepping (default 1 s): the bound on
    /// how long a step takes to notice a cancel that no event announced. It reads the run's header,
    /// never its state.
    pub cancel_poll_interval: Duration,
    /// How often a subscription re-reads the durable run (default 2 s): the bound on how long a
    /// subscriber takes to see a state change that no live event announced.
    pub view_poll_interval: Duration,
    /// How long a kept-open session may sit idle before it reads closed
    /// ([`adam_runtime::RuntimeBuilder::session_idle_ttl`]); default seven days. [`serve`]
    /// takes it from `SESSION_IDLE_DAYS` ([`ServiceConfig::sessions`]) instead.
    ///
    /// [`serve`]: crate::serve
    /// [`ServiceConfig::sessions`]: crate::ServiceConfig::sessions
    pub session_idle_ttl: Duration,
    /// How long a stopping worker waits for steps in flight before it aborts them and releases
    /// their leases ([`adam_runtime::RuntimeBuilder::drain_grace`]); `None` waits for ever.
    pub drain_grace: Option<Duration>,
}

impl Default for RuntimeOptions {
    fn default() -> Self {
        Self {
            worker_id: None,
            claim_scope: ClaimScope::Any,
            concurrency: 4,
            lease_ttl: Duration::from_secs(30),
            poll_interval: Duration::from_millis(250),
            cancel_poll_interval: Duration::from_secs(1),
            view_poll_interval: Duration::from_secs(2),
            session_idle_ttl: adam_runtime::DEFAULT_SESSION_IDLE_TTL,
            drain_grace: None,
        }
    }
}

/// How a process learns of what other processes do, and tells them: the runtime's live event sink
/// and (optionally) its [`Notifier`](adam_runtime::Notifier), plus the in-process
/// [`BroadcastSink`] the A2A backend streams from.
///
/// [`LiveSignals::local`] is the default and needs nothing: events reach only this process, and
/// other processes are found by polling the store. [`serve`](crate::serve) builds the Postgres
/// one (`adam-notify-postgres`), which also carries events and wake-up/cancel signals across
/// processes. A composition of your own may pass any [`EventSink`](adam_runtime::EventSink) and
/// `Notifier`; `sink` should deliver to `broadcast` first, or streams see nothing of this
/// process's runs.
#[derive(Clone)]
pub struct LiveSignals {
    /// What the A2A backend subscribes to, for SSE.
    pub broadcast: BroadcastSink,
    /// The runtime's event sink; it delivers to `broadcast` (and, across processes, beyond).
    pub sink: DynEventSink,
    /// The runtime's notifier, if any. `None`: only polling crosses a process boundary.
    pub notifier: Option<DynNotifier>,
}

impl LiveSignals {
    /// In-process only: a fresh [`BroadcastSink`] as both the sink and the backend's source, and
    /// no notifier.
    pub fn local() -> Self {
        let broadcast = BroadcastSink::default();
        Self {
            sink: Arc::new(broadcast.clone()),
            broadcast,
            notifier: None,
        }
    }
}

impl std::fmt::Debug for LiveSignals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveSignals")
            .field("notifier", &self.notifier.is_some())
            .finish_non_exhaustive()
    }
}

/// An agent service, composed: runtime (workers) and A2A backend over one store.
///
/// By default one process serves A2A *and* runs workers; replicas over the same database scale
/// horizontally through leases. With `ROLE` the two halves run in separate processes: a control
/// plane builds its service from a runtime that knows the agent as a starter only and uses
/// [`Service::router`], never [`Service::run_worker`]; a worker registers the whole agent and does
/// the opposite. The halves meet in the store, and the backend of a control plane learns what a
/// worker did by polling. With [`LiveSignals`] over Postgres `NOTIFY` (what [`serve`](crate::serve)
/// uses) they also meet in live events and wake-up signals, which only make that faster.
///
/// The backend serves the one agent `name` the service is built for: a task is a run of that
/// agent, and a run of another agent in the same database is refused (see
/// `adam_a2a_runtime::RuntimeTaskBackend`).
pub struct Service {
    /// The runtime; call [`Service::run_worker`] to advance runs.
    pub runtime: Runtime,
    /// The A2A backend over the runtime.
    pub backend: RuntimeTaskBackend,
}

impl Service {
    /// The service for the agent `name`, registered on `builder` (the root and its subagents with
    /// `Assembly::register`, or a starter only for a control plane), over [`LiveSignals::local`].
    pub fn new(builder: RuntimeBuilder, name: impl Into<String>, options: &RuntimeOptions) -> Self {
        Self::new_with(builder, name, options, LiveSignals::local())
    }

    /// [`Service::new`] with `live` in place of the in-process signals: events and wake-up
    /// signals that cross processes.
    pub fn new_with(
        builder: RuntimeBuilder,
        name: impl Into<String>,
        options: &RuntimeOptions,
        live: LiveSignals,
    ) -> Self {
        let LiveSignals {
            broadcast,
            sink,
            notifier,
        } = live;
        let mut builder = builder
            .event_sink(sink)
            .claim_scope(options.claim_scope)
            .concurrency(options.concurrency)
            .lease_ttl(options.lease_ttl)
            .poll_interval(options.poll_interval)
            .cancel_poll_interval(options.cancel_poll_interval)
            .session_idle_ttl(options.session_idle_ttl);
        if let Some(id) = &options.worker_id {
            builder = builder.worker_id(id.clone());
        }
        if let Some(grace) = options.drain_grace {
            builder = builder.drain_grace(grace);
        }
        if let Some(notifier) = notifier {
            builder = builder.notifier(notifier);
        }
        let runtime = builder.build();
        let backend = RuntimeTaskBackend::new(runtime.clone(), broadcast, name)
            .with_poll_interval(options.view_poll_interval);
        Self { runtime, backend }
    }

    /// Read A2A messages with `inbound` instead of the default
    /// ([`default_inbound`](adam_a2a_runtime::default_inbound)); `None` changes nothing.
    #[must_use]
    pub fn with_inbound(mut self, inbound: Option<InboundFn>) -> Self {
        if let Some(inbound) = inbound {
            self.backend = self.backend.with_inbound(move |message| inbound(message));
        }
        self
    }

    /// Serve `access-tier/v1` for an agent whose card declares `tiers`
    /// ([`RuntimeTaskBackend::with_access_tiers`]); `None` changes nothing.
    #[must_use]
    pub fn with_access_tiers(mut self, tiers: Option<adam_a2a::AccessTiers>) -> Self {
        if let Some(tiers) = tiers {
            self.backend = self.backend.with_access_tiers(tiers);
        }
        self
    }

    /// Serve `model-pick/v1` for an agent whose card offers `choices`
    /// ([`RuntimeTaskBackend::with_model_choices`]); `None` changes nothing.
    #[must_use]
    pub fn with_model_choices(mut self, choices: Option<adam_a2a::ModelChoices>) -> Self {
        if let Some(choices) = choices {
            self.backend = self.backend.with_model_choices(choices);
        }
        self
    }

    /// Serve `reasoning/v1` for an agent whose card lists `efforts`
    /// ([`RuntimeTaskBackend::with_reasoning_efforts`]); `None` changes nothing.
    #[must_use]
    pub fn with_reasoning_efforts(mut self, efforts: Option<adam_a2a::ReasoningEfforts>) -> Self {
        if let Some(efforts) = efforts {
            self.backend = self.backend.with_reasoning_efforts(efforts);
        }
        self
    }

    /// Serve `commands/v1` for an agent whose card lists `commands`
    /// ([`RuntimeTaskBackend::with_commands`]); `None` changes nothing.
    #[must_use]
    pub fn with_commands(mut self, commands: Option<adam_a2a_runtime::Commands>) -> Self {
        if let Some(commands) = commands {
            self.backend = self.backend.with_commands(commands);
        }
        self
    }

    /// Serve `memory/v1` ([`RuntimeTaskBackend::with_memory`]); the caller lists the extension on the card.
    #[must_use]
    pub fn with_memory(mut self, memory: adam_a2a_runtime::MemoryPages) -> Self {
        self.backend = self.backend.with_memory(memory);
        self
    }

    /// Serve `schedules/v1` ([`RuntimeTaskBackend::with_schedules`]); the caller lists the extension on the card.
    #[must_use]
    pub fn with_schedules(mut self, schedules: adam_a2a_runtime::Schedules) -> Self {
        self.backend = self.backend.with_schedules(schedules);
        self
    }

    /// Serve `resources/v1` ([`RuntimeTaskBackend::with_resources`]); the caller lists the extension on the card.
    #[must_use]
    pub fn with_resources(mut self, resources: adam_a2a_runtime::Resources) -> Self {
        self.backend = self.backend.with_resources(resources);
        self
    }

    /// Serve `agent-mode/v1` for an agent whose card declares `modes`
    /// ([`RuntimeTaskBackend::with_agent_modes`]); `None` changes nothing.
    #[must_use]
    pub fn with_agent_modes(mut self, modes: Option<adam_a2a::AgentModes>) -> Self {
        if let Some(modes) = modes {
            self.backend = self.backend.with_agent_modes(modes);
        }
        self
    }

    /// Serve `identity/v1` ([`RuntimeTaskBackend::with_person_gate`]): every message is checked
    /// for who it is sent for before anything is written. `None` changes nothing. The caller lists
    /// the extension on the card.
    #[must_use]
    pub fn with_person_gate(mut self, gate: Option<Arc<adam_person::PersonGate>>) -> Self {
        if let Some(gate) = gate {
            self.backend = self.backend.with_person_gate(gate);
        }
        self
    }

    /// Hold the assertion of each verified message for the lease of the person's GitHub token
    /// ([`RuntimeTaskBackend::with_person_access`]); `None` changes nothing.
    #[must_use]
    pub fn with_person_access(mut self, access: Option<Arc<adam_person::PersonAccess>>) -> Self {
        if let Some(access) = access {
            self.backend = self.backend.with_person_access(access);
        }
        self
    }

    /// Serve `child-sessions/v1` for an agent whose card lists `sessions`
    /// ([`RuntimeTaskBackend::with_child_sessions`]); `None` changes nothing. A helper that is not
    /// registered on the runtime is refused by the backend: check
    /// [`child_sessions`](Self::child_sessions) afterwards before listing the extension.
    #[must_use]
    pub fn with_child_sessions(
        mut self,
        sessions: Option<adam_a2a_runtime::ChildSessions>,
    ) -> Self {
        if let Some(sessions) = sessions {
            self.backend = self.backend.with_child_sessions(sessions);
        }
        self
    }

    /// The sessions the backend serves `child-sessions/v1` for, if it does.
    pub fn child_sessions(&self) -> Option<&adam_a2a_runtime::ChildSessions> {
        self.backend.child_sessions()
    }

    /// The models the backend serves `model-pick/v1` for, if it does.
    pub fn model_choices(&self) -> Option<&adam_a2a::ModelChoices> {
        self.backend.model_choices()
    }

    /// The modes the backend serves `agent-mode/v1` for, if it does.
    pub fn agent_modes(&self) -> Option<&adam_a2a::AgentModes> {
        self.backend.agent_modes()
    }

    /// The levels the backend serves `reasoning/v1` for, if it does.
    pub fn reasoning_efforts(&self) -> Option<&adam_a2a::ReasoningEfforts> {
        self.backend.reasoning_efforts()
    }

    /// Advance runs until `shutdown` resolves; in-flight steps finish first.
    ///
    /// # Errors
    ///
    /// Whatever `Runtime::run_worker` reports.
    pub async fn run_worker(
        &self,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), RuntimeError> {
        self.runtime.run_worker(shutdown).await
    }

    /// The A2A router (agent card, JSON-RPC, `/healthz`) for `card`, with `auth`.
    pub fn router(&self, card: AgentCardConfig, auth: AuthConfig) -> Router {
        router(&self.backend, card, auth)
    }

    /// [`router`](Self::router) with `options`: push notifications and the signature of the card.
    pub fn router_with_options(
        &self,
        card: AgentCardConfig,
        auth: AuthConfig,
        options: ServerOptions,
    ) -> Router {
        router_with_options(&self.backend, card, auth, options)
    }
}

/// The A2A router (agent card, JSON-RPC, HTTP+JSON, `/healthz`) over `backend`, for a composition that holds
/// the runtime and the backend itself, and for a test: the **standard bindings are on** here (`a2a.standard`). A process that
/// is configured (`serve`) has them off unless `A2A_STANDARD` says so.
pub fn router(backend: &RuntimeTaskBackend, card: AgentCardConfig, auth: AuthConfig) -> Router {
    router_with_options(
        backend,
        card,
        auth,
        ServerOptions::default().with_standard(true),
    )
}

/// [`router`] with [`ServerOptions`]: push notifications
/// ([`ServerOptions::with_push`]) and the signature of the card
/// ([`ServerOptions::with_card_signer`]).
pub fn router_with_options(
    backend: &RuntimeTaskBackend,
    card: AgentCardConfig,
    auth: AuthConfig,
    options: ServerOptions,
) -> Router {
    A2aServer::router_with_options(card, Arc::new(backend.clone()), auth, options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_core::RunId;
    use adam_runtime::{EventSink as _, RunEvent};

    #[tokio::test]
    async fn local_signals_deliver_events_to_the_broadcast_and_have_no_notifier() {
        let live = LiveSignals::local();
        assert!(live.notifier.is_none());
        let run = RunId::new();
        let mut sub = live.broadcast.subscribe_run(run);
        live.sink
            .emit(
                run,
                "agent",
                RunEvent::Progress {
                    message: "hi".into(),
                },
            )
            .await;
        let got = tokio::time::timeout(Duration::from_secs(1), sub.recv())
            .await
            .expect("the sink delivers to the broadcast");
        assert_eq!(
            got,
            Some(RunEvent::Progress {
                message: "hi".into()
            })
        );
        // Two `local()` values share nothing.
        let unrelated = LiveSignals::local();
        let mut other = unrelated.broadcast.subscribe_run(run);
        live.sink
            .emit(
                run,
                "agent",
                RunEvent::Progress {
                    message: "again".into(),
                },
            )
            .await;
        assert!(
            tokio::time::timeout(Duration::from_millis(50), other.recv())
                .await
                .is_err()
        );
    }

    #[test]
    fn the_defaults_are_four_runs_at_once_and_any_runs_claim_scope() {
        let options = RuntimeOptions::default();
        assert_eq!(options.concurrency, 4);
        assert_eq!(options.claim_scope, ClaimScope::Any);
        assert_eq!(options.worker_id, None);
        // Three intervals, three jobs: the worker's idle poll, a step's cancel watch, a
        // subscription's fallback.
        assert_eq!(options.poll_interval, Duration::from_millis(250));
        assert_eq!(options.cancel_poll_interval, Duration::from_secs(1));
        assert_eq!(options.view_poll_interval, Duration::from_secs(2));
        assert!(format!("{:?}", LiveSignals::local()).contains("notifier: false"));
    }
}
