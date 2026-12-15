//! How the environment is made: what the coder's configuration (`RUN_POD_*`) says.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::guard::Thresholds;
use crate::invocation::DEFAULT_ADAM_EXEC;

/// The directory the template mounts the tools in (`adam-exec`), read-only, in the run container.
pub const TOOLS_DIR: &str = "/opt/adam/bin";

/// The name of the container the commands run in unless told otherwise.
pub const DEFAULT_CONTAINER: &str = "run";

/// The names of the coder's own variables that `adam-kube-exec` needs to reach the cluster. The
/// client is started with an empty environment and these (the ones that are set), so that none of the
/// coder's secrets is in its environment.
pub const CLIENT_ENV: &[&str] = &[
    "KUBERNETES_SERVICE_HOST",
    "KUBERNETES_SERVICE_PORT",
    "KUBECONFIG",
    "HOME",
    "PATH",
];

/// What the CPU guard does with a pod it flags under rule R1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    /// Log and count; the run goes on.
    Flag,
    /// Cancel the run (reason `cpu_guard`), delete the pod, and refuse a pod for the run again.
    Stop,
}

impl GuardAction {
    /// The label, log value and configuration value: `flag`, `stop`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Stop => "stop",
        }
    }
}

/// The CPU guard of the run pods (mining detection, draft): off unless [`Settings::cpu_guard`] is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuardSettings {
    /// The numbers the rules use; checked by [`Thresholds::check`].
    pub thresholds: Thresholds,
    /// What an R1 flag does.
    pub action: GuardAction,
}

/// How the environment is made. [`Settings::new`] has the defaults of the coder's configuration.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The namespace the run pods are made in (`RUN_POD_NAMESPACE`): the coder's own.
    pub namespace: String,
    /// The release's `app.kubernetes.io/instance` label value (`RUN_POD_INSTANCE`): the pods this
    /// deployment lists, sweeps and counts are the ones that carry it.
    pub instance: String,
    /// The worker making the pods (`WORKER_ID`, else the deployment's id): the idle timeout is that
    /// worker's own.
    pub worker: String,
    /// The name of the container the commands run in (`RUN_POD_CONTAINER`).
    pub container: String,
    /// The program that runs one command in a pod (`RUN_POD_EXEC_BINARY`): `adam-kube-exec`.
    pub exec_client: PathBuf,
    /// Where `adam-exec` is in the run container.
    pub adam_exec: String,
    /// Where the tools are in the run container ([`TOOLS_DIR`]).
    pub tools_dir: String,
    /// How long a pod may take to be ready (`RUN_POD_READY_TIMEOUT_SECS`, 300): scheduling, pulling
    /// the image, starting.
    pub ready_timeout: Duration,
    /// How often the pod is read while waiting when the watch cannot be kept (2 seconds).
    pub ready_poll: Duration,
    /// How long no command may have used a pod before it is deleted (`RUN_POD_IDLE_SECS`, 900);
    /// `None` keeps it until the run ends. The chart's `runPods.waitSecs` must be at least this
    /// plus the sweep interval and the 2 s delete grace: the chart refuses a smaller wait.
    pub idle: Option<Duration>,
    /// How often the idle sweep looks (60 seconds). With `idle` it bounds how long a slot stays
    /// taken, which is what `RUN_POD_WAIT_SECS` (`runPods.waitSecs`) must outlast.
    pub reap_every: Duration,
    /// How long stopping a command, or asking whether the pod is busy, may take (15 seconds).
    pub exec_timeout: Duration,
    /// The environment variables `adam-kube-exec` is started with, besides nothing: see
    /// [`CLIENT_ENV`]. [`Settings::new`] reads those names from the process.
    pub client_env: BTreeMap<String, String>,
    /// The image prefixes a repository may name (`RUN_POD_REPOSITORY_IMAGES`, chart
    /// `runPods.repositoryImages.allowedPrefixes`): empty allows none, and then the coder never
    /// offers a repository's own image (ADR 0052). The admission policy is the control that holds.
    pub repository_images: Vec<String>,
    /// The `workspace` image the deployment pins by digest, as `<name>@sha256:<digest>`
    /// (`RUN_POD_WORKSPACE_IMAGE`): the default dev container of a repository that opted in and has
    /// no `devcontainer.json` (ADR 0052 slice 7b). `None` pins none. It is the deployment's own
    /// value, so it is not matched against [`repository_images`](Self::repository_images); the
    /// admission policy must still admit it.
    pub workspace_image: Option<String>,
    /// The CPU guard (`RUN_POD_CPU_GUARD*`); `None` is off, and then no request is made to the
    /// metrics API and no pod is asked anything for it.
    pub cpu_guard: Option<GuardSettings>,
}

impl Settings {
    /// The defaults, for the pods of the release `instance` in `namespace`, made by `worker`.
    pub fn new(
        namespace: impl Into<String>,
        instance: impl Into<String>,
        worker: impl Into<String>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            instance: instance.into(),
            worker: worker.into(),
            container: DEFAULT_CONTAINER.to_owned(),
            exec_client: PathBuf::from("adam-kube-exec"),
            adam_exec: DEFAULT_ADAM_EXEC.to_owned(),
            tools_dir: TOOLS_DIR.to_owned(),
            ready_timeout: Duration::from_secs(300),
            ready_poll: Duration::from_secs(2),
            idle: Some(Duration::from_secs(900)),
            reap_every: Duration::from_secs(60),
            exec_timeout: Duration::from_secs(15),
            client_env: CLIENT_ENV
                .iter()
                .filter_map(|name| {
                    std::env::var(name)
                        .ok()
                        .map(|value| ((*name).to_owned(), value))
                })
                .collect(),
            repository_images: Vec::new(),
            workspace_image: None,
            cpu_guard: None,
        }
    }
}
