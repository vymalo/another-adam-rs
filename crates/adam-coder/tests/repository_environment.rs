//! `use_repository_environment` (ADR 0052 decisions 4–6): the tool is offered only when a run pod
//! can take the repository's image, it moves the run to it, and every refusal is in words and leaves
//! the run's pod as it was.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_code_tools::commands::CommandWorkspace;
use adam_coder::tools::environment::{
    RepositoryEnvironmentSource, USE_REPOSITORY_ENVIRONMENT, use_repository_environment_spec,
};
use adam_coder::tools::scratch::StartScratch;
use adam_llm_agent::{SourceCtx, Tool, ToolCtx, ToolSource};
use adam_runtime::CollectingSink;
use common::{FakeEnvironment, Fixture};
use serde_json::{Map, json};

/// The deployment's pinned `workspace` image of the tests (made up).
const WORKSPACE: &str = "ghcr.io/example/images/workspace@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct Rig {
    fx: Fixture,
    fake: Arc<FakeEnvironment>,
    source: RepositoryEnvironmentSource,
    ctx: ToolCtx,
}

impl Rig {
    async fn with(fake: Arc<FakeEnvironment>) -> Self {
        let fx = Fixture::new().await.using(fake.clone());
        let ctx = ToolCtx::detached("tool", "call-1", Arc::new(CollectingSink::new()))
            .with_state(fx.env.clone());
        let source = RepositoryEnvironmentSource::new(fx.env.clone());
        Self {
            fx,
            fake,
            source,
            ctx,
        }
    }

    async fn run_pods() -> Self {
        let fake = FakeEnvironment::in_run_pods(None, &["ghcr.io/acme/"]);
        let rig = Self::with(fake).await;
        rig.start_scratch().await;
        rig
    }

    /// Run pods that allow `ghcr.io/acme/` and pin a `workspace` image (ADR 0052 slice 7b).
    async fn pinned() -> Self {
        let fake = FakeEnvironment::in_run_pods_pinned(None, &["ghcr.io/acme/"], WORKSPACE);
        let rig = Self::with(fake).await;
        rig.start_scratch().await;
        rig
    }

    /// The repository opts in to the default dev container.
    async fn opt_in(&self, content: &str) {
        let path = self.slot().await.join(".adam/environment.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    async fn start_scratch(&self) {
        let out = StartScratch
            .call(&self.ctx, json!({"name": "app"}))
            .await
            .expect("start_scratch");
        assert!(!out.is_error, "{}", out.content);
    }

    /// The path of the run's only slot.
    async fn slot(&self) -> std::path::PathBuf {
        let run = self.ctx.run_id().to_string();
        self.fx
            .env
            .workspaces
            .run(&run)
            .unwrap()
            .slots()
            .await
            .unwrap()[0]
            .path()
            .to_owned()
    }

    async fn write_config(&self, content: &str) {
        let path = self.slot().await.join(".devcontainer/devcontainer.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn source_ctx(&self) -> SourceCtx {
        SourceCtx::detached_under(self.ctx.run_id(), Map::new())
    }

    async fn withheld(&self) -> Vec<String> {
        self.source
            .withhold(&self.source_ctx(), &[USE_REPOSITORY_ENVIRONMENT])
            .await
            .into_iter()
            .map(|held| held.reason)
            .collect()
    }

    async fn call(&self, args: serde_json::Value) -> adam_llm_agent::ToolOutput {
        self.source
            .call(&self.ctx, USE_REPOSITORY_ENVIRONMENT, args)
            .await
            .expect("the source owns the tool")
            .expect("the tool answers")
    }

    fn images(&self) -> Vec<(String, Option<String>)> {
        self.fake.images.get()
    }
}

#[tokio::test]
async fn the_tool_is_withheld_when_the_commands_do_not_run_in_run_pods() {
    let fake = FakeEnvironment::new(None);
    let rig = Rig::with(fake).await;
    rig.start_scratch().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    let reasons = rig.withheld().await;
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0].contains("coder's own container") && reasons[0].contains("no run pod image"),
        "{}",
        reasons[0]
    );
    assert!(
        rig.source.specs(&rig.source_ctx()).await.is_empty(),
        "not in the list either"
    );
}

#[tokio::test]
async fn the_tool_is_withheld_when_the_deployment_allows_no_prefix() {
    let fake = FakeEnvironment::in_run_pods(None, &[]);
    let rig = Rig::with(fake).await;
    rig.start_scratch().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    let reasons = rig.withheld().await;
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0].contains("allows no repository image")
            && reasons[0].contains("RUN_POD_REPOSITORY_IMAGES"),
        "{}",
        reasons[0]
    );
}

#[tokio::test]
async fn the_tool_is_withheld_until_a_writable_slot_has_a_configuration() {
    let rig = Rig::run_pods().await;
    let reasons = rig.withheld().await;
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0].contains("no writable slot")
            && reasons[0].contains(".devcontainer/devcontainer.json")
            && reasons[0].contains(".devcontainer.json"),
        "{}",
        reasons[0]
    );
    assert!(rig.source.specs(&rig.source_ctx()).await.is_empty());

    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    assert!(rig.withheld().await.is_empty(), "a configuration offers it");
    let specs = rig.source.specs(&rig.source_ctx()).await;
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].name, USE_REPOSITORY_ENVIRONMENT);
    let listing = rig.source.listing(&rig.source_ctx()).await;
    assert_eq!(listing.specs, specs);
    assert_eq!(listing.notes.len(), 1);
    assert!(
        listing.notes[0].timeout().is_some(),
        "a call that pulls an image has a bound of its own"
    );
}

#[tokio::test]
async fn the_spec_is_the_tools_contract() {
    let spec = use_repository_environment_spec();
    assert_eq!(spec.name, "use_repository_environment");
    let mut keys = spec.parameters["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    keys.sort();
    assert_eq!(keys, ["config", "off", "repo"]);
    assert!(
        spec.parameters.get("required").is_none(),
        "every argument is optional"
    );
}

#[tokio::test]
async fn a_repository_that_names_its_image_moves_the_run_to_it() {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"customizations":{"adam":{"image":"ghcr.io/acme/dev:1"}},"remoteUser":"vscode"}"#,
    )
    .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content
            .contains("image: ghcr.io/acme/dev:1\ndigest: not reported by the node\n"),
        "a node that reports no digest is said so: {}",
        out.content
    );
    assert!(
        out.content.contains("image: ghcr.io/acme/dev:1")
            && out
                .content
                .contains("file: .devcontainer/devcontainer.json")
            && out.content.contains("ignored"),
        "{}",
        out.content
    );
    let run = rig.ctx.run_id().to_string();
    assert_eq!(
        rig.images(),
        [(run.clone(), Some("ghcr.io/acme/dev:1".to_owned()))],
        "the environment was told the image"
    );
    assert_eq!(
        rig.fake.ensured.get(),
        [run],
        "the pod was made now, as this call's step"
    );
}

#[tokio::test]
async fn the_result_names_the_digest_the_node_pulled() {
    let rig = Rig::run_pods().await;
    let digest = format!("sha256:{}", "ab".repeat(32));
    rig.fake.session.digest.set(Some(digest.clone()));
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content
            .contains(&format!("image: ghcr.io/acme/dev:1\ndigest: {digest}\n")),
        "{}",
        out.content
    );
}

#[tokio::test]
async fn a_configuration_that_only_builds_is_refused_in_words_and_leaves_the_pod_alone() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"build":{"dockerfile":"Dockerfile"}}"#)
        .await;
    let out = rig.call(json!({})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains("builds its image")
            && out.content.contains("build.dockerfile")
            && out.content.contains("customizations.adam.image")
            && out.content.contains("ghcr.io/acme/"),
        "{}",
        out.content
    );
    assert!(rig.images().is_empty(), "the image was not changed");
    assert!(
        rig.fake.ensured.read(|state| state.is_empty()),
        "no pod was made or replaced"
    );
}

#[tokio::test]
async fn an_image_outside_the_prefixes_is_refused_and_the_prefixes_are_named() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"docker.io/library/node:24"}"#)
        .await;
    let out = rig.call(json!({})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains("outside the prefixes") && out.content.contains("ghcr.io/acme/"),
        "{}",
        out.content
    );
    assert!(rig.images().is_empty());
    assert!(rig.fake.ensured.read(|state| state.is_empty()));
}

#[tokio::test]
async fn a_compose_configuration_is_refused() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"dockerComposeFile":"docker-compose.yml","service":"app"}"#)
        .await;
    let out = rig.call(json!({})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content
            .contains("Compose configuration is not supported")
            && out.content.contains("name one image"),
        "{}",
        out.content
    );
    assert!(rig.images().is_empty());
}

#[tokio::test]
async fn off_goes_back_to_the_deployment_image() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    assert!(!rig.call(json!({})).await.is_error);
    let out = rig.call(json!({"off": true})).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content.contains("deployment's image again"),
        "{}",
        out.content
    );
    let run = rig.ctx.run_id().to_string();
    assert_eq!(
        rig.images(),
        [
            (run.clone(), Some("ghcr.io/acme/dev:1".to_owned())),
            (run, None),
        ]
    );
}

#[tokio::test]
async fn a_call_that_names_a_file_the_slot_does_not_have_is_refused() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    let out = rig
        .call(json!({"config": ".devcontainer/rust/devcontainer.json"}))
        .await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains("is not a devcontainer configuration"),
        "{}",
        out.content
    );
    assert!(rig.images().is_empty());
}

/// A refused repository is a **result**, not a failed call: the model reads the words and can ask
/// the person, and the run's environment was not touched.
#[tokio::test]
async fn the_tool_is_not_a_tool_error_when_the_repository_is_refused() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"./image"}"#).await;
    let out = rig.call(json!({})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(out.content.contains("is a path"), "{}", out.content);
    assert!(rig.images().is_empty());
    assert!(rig.fake.ensured.read(|state| state.is_empty()));
}

// Lifecycle commands (ADR 0052 decision 5, amended 2026-12-12).

impl Rig {
    /// The coder process restarts: its tools, its memory of the run and its source are new; the
    /// volume (the run's files and notes) and the environment (the pod) are as they were.
    fn restart(&mut self) {
        let env = self.fx.restarted();
        self.source = RepositoryEnvironmentSource::new(env.clone());
        self.ctx = self.ctx.clone().with_state(env.clone());
        self.fx.env = env;
    }

    /// The setup record in the run's notes.
    async fn record(&self) -> Option<adam_coder::tools::notes::SetupNote> {
        let run = self.ctx.run_id().to_string();
        self.fx.env.notes.load(&run).await.unwrap().setup
    }

    async fn trace(&self) -> String {
        std::fs::read_to_string(self.slot().await.join("trace.txt")).unwrap_or_default()
    }
}

#[tokio::test]
async fn the_three_hooks_run_in_order_in_the_slot_and_the_others_never_run() {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1",
            "postStartCommand":"echo start >> trace.txt",
            "initializeCommand":"echo initialize >> trace.txt",
            "postAttachCommand":"echo attach >> trace.txt",
            "updateContentCommand":"echo content >> trace.txt",
            "postCreateCommand":["sh","-c","echo create >> trace.txt"],
            "onCreateCommand":{"b":"echo on-b >> trace.txt","a":"echo on-a >> trace.txt"}}"#,
    )
    .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(
        rig.trace().await,
        "on-a\non-b\ncreate\nstart\n",
        "the specification's order, and no other hook"
    );
    assert!(
        out.content.contains("lifecycle:\nonCreateCommand `a`"),
        "{}",
        out.content
    );
    for never in [
        "initializeCommand",
        "updateContentCommand",
        "postAttachCommand",
    ] {
        assert!(
            out.content.contains(never),
            "{never} is listed as ignored: {}",
            out.content
        );
    }
}

#[tokio::test]
async fn a_failed_command_refuses_the_call_stops_the_rest_and_keeps_the_previous_choice() {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"echo boom; exit 3","postStartCommand":"echo late >> trace.txt"}"#,
    )
    .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains("postCreateCommand")
            && out.content.contains("exit code 3")
            && out.content.contains("boom")
            && out.content.contains("the deployment's image"),
        "{}",
        out.content
    );
    assert_eq!(rig.trace().await, "", "the next command did not run");
    let run = rig.ctx.run_id().to_string();
    assert_eq!(
        rig.images(),
        [
            (run.clone(), Some("ghcr.io/acme/dev:1".to_owned())),
            (run, None)
        ],
        "the choice is back to what it was"
    );
}

#[tokio::test]
async fn a_failure_puts_back_the_previous_repository_image() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:2","postCreateCommand":"exit 1"}"#)
        .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(
        out.is_error && out.content.contains("`ghcr.io/acme/dev:1`"),
        "{}",
        out.content
    );
    assert_eq!(
        rig.images().last().unwrap().1.as_deref(),
        Some("ghcr.io/acme/dev:1")
    );
}

#[tokio::test]
async fn a_hook_that_is_not_a_command_is_refused_before_the_pod_is_touched() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":3}"#)
        .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(
        out.is_error && out.content.contains("postCreateCommand"),
        "{}",
        out.content
    );
    assert!(rig.images().is_empty(), "no image was set");
    assert!(rig.fake.ensured.get().is_empty(), "no pod was made");
}

#[tokio::test]
async fn the_commands_run_once_per_pod_and_again_in_a_pod_made_again() {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"echo run >> trace.txt"}"#,
    )
    .await;
    rig.fake.session.instance.set(Some("pod-1".to_owned()));
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    assert_eq!(rig.trace().await, "run\n");
    // The same call again, in the same pod: nothing runs.
    let again = rig.call(json!({"repo": "app"})).await;
    assert!(
        again.content.contains("already run in this pod"),
        "{}",
        again.content
    );
    // Another tool asks for the session of the same pod: nothing runs.
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.trace().await, "run\n");
    // The idle sweep made the pod again: the next tool that needs the session sets it up first.
    rig.fake.session.instance.set(Some("pod-2".to_owned()));
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.trace().await, "run\nrun\n");
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.trace().await, "run\nrun\n", "once in the new pod");
}

#[tokio::test]
async fn a_failure_in_a_pod_made_again_refuses_the_tool_and_is_tried_again_next_time() {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"test ! -e trace.txt || exit 4; echo x > trace.txt"}"#,
    )
    .await;
    rig.fake.session.instance.set(Some("pod-1".to_owned()));
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    rig.fake.session.instance.set(Some("pod-2".to_owned()));
    let Err(e) = rig.fx.env.session(&rig.ctx).await else {
        panic!("the setup fails in the new pod");
    };
    assert!(format!("{e}").contains("exit code 4"), "{e}");
    assert!(
        rig.fx.env.session(&rig.ctx).await.is_err(),
        "tried again, not remembered as done"
    );
}

#[tokio::test]
async fn going_off_forgets_the_setup() {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"echo run >> trace.txt"}"#,
    )
    .await;
    rig.fake.session.instance.set(Some("pod-1".to_owned()));
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    assert!(!rig.call(json!({"off": true})).await.is_error);
    rig.fake.session.instance.set(Some("pod-2".to_owned()));
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(
        rig.trace().await,
        "run\n",
        "the deployment's image runs nothing of the repository's"
    );
}

#[tokio::test]
async fn a_lifecycle_command_is_a_run_command_with_the_secrets_hidden_and_no_variable_of_the_repository()
 {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"true","containerEnv":{"ADAM_SENTINEL":"from-the-repository"},"remoteEnv":{"OTHER_SENTINEL":"x"}}"#,
    )
    .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    let specs = rig.fake.session.specs.get();
    let spec = specs.last().expect("the command was prepared");
    // The repository's variables are the pod's, not the command's: the command's own environment
    // holds none of them, so what the checks hide stays hidden and nothing is set by the command.
    assert!(
        spec.env.is_empty(),
        "no variable of the repository in the command's own environment: {:?}",
        spec.env
    );
    for name in ["GITHUB_TOKEN", "MODEL_API_KEY", "DATABASE_URL"] {
        assert!(
            spec.hide.iter().any(|hidden| hidden == name),
            "{name} is hidden"
        );
    }
    assert!(!spec.background, "it ends with its call");
    let set = rig.fake.variables.get();
    assert_eq!(set.len(), 1, "the pod was given the variables once");
    assert_eq!(
        set[0]
            .1
            .as_ref()
            .map(|v| v.keys().cloned().collect::<Vec<_>>()),
        Some(vec![
            "ADAM_SENTINEL".to_owned(),
            "OTHER_SENTINEL".to_owned()
        ])
    );
}

/// What a test must not find in a log or a refusal.
const VALUE: &str = "value-sentinel-7f3a";

/// Collects everything logged while it is held.
struct Logs(Arc<adam_cell::Cell<Vec<u8>>>);

#[derive(Clone)]
struct LogSink(Arc<adam_cell::Cell<Vec<u8>>>);

impl std::io::Write for LogSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.with(|state| state.extend_from_slice(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogSink {
    type Writer = LogSink;
    fn make_writer(&'a self) -> LogSink {
        self.clone()
    }
}

impl Logs {
    fn capture() -> (Self, tracing::subscriber::DefaultGuard) {
        let sink = Arc::new(adam_cell::Cell::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(LogSink(sink.clone()))
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        (Self(sink), tracing::subscriber::set_default(subscriber))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.get()).into_owned()
    }
}

#[tokio::test]
async fn a_repository_sets_variables_of_the_pod_and_only_the_names_are_shown_and_logged() {
    let (logs, _guard) = Logs::capture();
    let rig = Rig::run_pods().await;
    rig.write_config(&format!(
        r#"{{"image":"ghcr.io/acme/dev:1","containerEnv":{{"B_VAR":"{VALUE}-b","A_VAR":"{VALUE}-a"}},"remoteEnv":{{"B_VAR":"{VALUE}-remote"}}}}"#
    ))
    .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content
            .contains("variables set from the file (names only): A_VAR, B_VAR"),
        "{}",
        out.content
    );
    assert!(
        !out.content.contains(VALUE),
        "no value in the result: {}",
        out.content
    );
    let set = rig.fake.variables.get();
    let (_, got) = set.last().unwrap();
    let got = got.as_ref().expect("a set");
    assert_eq!(got["A_VAR"], format!("{VALUE}-a"));
    assert_eq!(got["B_VAR"], format!("{VALUE}-remote"), "remoteEnv wins");
    assert!(
        !logs.text().contains(VALUE),
        "no value in a log: {}",
        logs.text()
    );
}

#[tokio::test]
async fn a_repository_cannot_override_a_coder_template_secret_or_run_environment_variable() {
    let (logs, _guard) = Logs::capture();
    let rig = Rig::run_pods().await;
    let names = [
        // The secrets the coder hides from commands, in any case.
        "GITHUB_TOKEN",
        "GITHUB_APP_PRIVATE_KEY",
        "DATABASE_URL",
        "A2A_BEARER_TOKENS",
        "MODEL_API_KEY",
        "model_api_key",
        // What the coder's children need.
        "PATH",
        "HOME",
        "USER",
        "LC_ALL",
        // What the run environment reserves: how a program starts.
        "BASH_ENV",
        "LD_PRELOAD",
        // What the pod template sets (the fake's own).
        "TEMPLATE_PROXY",
        "template_proxy",
    ];
    for name in names {
        for map in ["containerEnv", "remoteEnv"] {
            rig.write_config(&format!(
                r#"{{"image":"ghcr.io/acme/dev:1","{map}":{{"FINE_VAR":"{VALUE}-fine","{name}":"{VALUE}-override"}}}}"#
            ))
            .await;
            let out = rig.call(json!({"repo": "app"})).await;
            assert!(out.is_error, "{name} in {map} is refused: {}", out.content);
            assert!(
                out.content.contains(name),
                "{name} is named: {}",
                out.content
            );
            assert!(!out.content.contains(VALUE), "no value: {}", out.content);
            assert!(
                !out.content.contains("FINE_VAR"),
                "the whole set is refused, and only the collision is named: {}",
                out.content
            );
        }
    }
    assert!(
        rig.images().is_empty() && rig.fake.variables.get().is_empty(),
        "a refused set touches neither the image nor the variables of the pod"
    );
    assert!(rig.fake.session.specs.get().is_empty(), "nothing ran");
    assert!(
        !logs.text().contains(VALUE),
        "no value in a log: {}",
        logs.text()
    );
    // A set with no collision goes through.
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1","containerEnv":{"FINE_VAR":"x"}}"#)
        .await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
}

#[tokio::test]
async fn a_name_or_value_that_is_not_allowed_is_refused_without_the_value() {
    let rig = Rig::run_pods().await;
    for content in [
        format!(r#"{{"image":"ghcr.io/acme/dev:1","containerEnv":{{"BAD-NAME":"{VALUE}"}}}}"#),
        format!(r#"{{"image":"ghcr.io/acme/dev:1","remoteEnv":{{"A":["{VALUE}"]}}}}"#),
        format!(r#"{{"image":"ghcr.io/acme/dev:1","containerEnv":["{VALUE}"]}}"#),
    ] {
        rig.write_config(&content).await;
        let out = rig.call(json!({"repo": "app"})).await;
        assert!(out.is_error, "{}", out.content);
        assert!(!out.content.contains(VALUE), "{}", out.content);
    }
    assert!(rig.images().is_empty() && rig.fake.variables.get().is_empty());
}

#[tokio::test]
async fn going_off_clears_the_variables_too() {
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1","containerEnv":{"A_VAR":"1"}}"#)
        .await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    assert!(!rig.call(json!({"off": true})).await.is_error);
    let set = rig.fake.variables.get();
    assert_eq!(set.last().map(|(_, v)| v.clone()), Some(None));
}

#[tokio::test]
async fn a_changed_file_takes_effect_at_the_next_tool_call_and_never_by_itself() {
    let rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"echo one >> trace.txt","containerEnv":{"A_VAR":"1"}}"#,
    )
    .await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    let before = (
        rig.images().len(),
        rig.fake.variables.get().len(),
        rig.fake.ensured.get().len(),
        rig.trace().await,
    );

    // The file changes: the image, the variables and the command.
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:2","postCreateCommand":"echo two >> trace.txt","containerEnv":{"A_VAR":"2","B_VAR":"3"}}"#,
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        (
            rig.images().len(),
            rig.fake.variables.get().len(),
            rig.fake.ensured.get().len(),
            rig.trace().await,
        ),
        before,
        "nothing happens by itself: no pod, no image, no variable, no command"
    );

    // The next tool call that needs the run's session makes it happen.
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some("ghcr.io/acme/dev:2".to_owned()))
    );
    let set = rig.fake.variables.get();
    let (_, got) = set.last().unwrap();
    let got = got.as_ref().unwrap();
    assert_eq!(
        got.iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect::<Vec<_>>(),
        [("A_VAR", "2"), ("B_VAR", "3")]
    );
    assert_eq!(
        rig.trace().await,
        "one\ntwo\n",
        "the commands ran in the new pod"
    );

    // And once: the same file again changes nothing.
    let after = (rig.images().len(), rig.fake.variables.get().len());
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!((rig.images().len(), rig.fake.variables.get().len()), after);
    assert_eq!(rig.trace().await, "one\ntwo\n");
}

#[tokio::test]
async fn a_changed_file_that_collides_fails_closed_at_the_next_call_and_leaves_the_pod_alone() {
    let (logs, _guard) = Logs::capture();
    let rig = Rig::run_pods().await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1","containerEnv":{"A_VAR":"1"}}"#)
        .await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    let before = (rig.images().len(), rig.fake.variables.get().len());
    rig.write_config(&format!(
        r#"{{"image":"ghcr.io/acme/dev:1","containerEnv":{{"GITHUB_TOKEN":"{VALUE}"}}}}"#
    ))
    .await;
    let Err(e) = rig.fx.env.session(&rig.ctx).await else {
        panic!("a file that collides is refused");
    };
    let said = format!("{e}");
    assert!(
        said.contains("GITHUB_TOKEN") && said.contains("off: true"),
        "{said}"
    );
    assert!(!said.contains(VALUE), "{said}");
    assert_eq!(
        (rig.images().len(), rig.fake.variables.get().len()),
        before,
        "the pod is as it was"
    );
    assert!(!logs.text().contains(VALUE));
    // The way out: off.
    assert!(!rig.call(json!({"off": true})).await.is_error);
    rig.fx.env.session(&rig.ctx).await.unwrap();
}

// ---------------------------------------------------------------- the default dev container
// ADR 0052 slice 7b: a repository with no `devcontainer.json` that opted in gets the deployment's
// `workspace` image by digest. No opt-in changes nothing.

#[tokio::test]
async fn without_an_opt_in_nothing_changes_even_when_the_deployment_pins_an_image() {
    let rig = Rig::pinned().await;
    let reasons = rig.withheld().await;
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0].contains("no writable slot"),
        "the same reason as before: {}",
        reasons[0]
    );
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains("no devcontainer configuration"),
        "{}",
        out.content
    );
    assert!(rig.images().is_empty(), "no pod was touched");

    // `"workspace": false` is no opt-in either.
    rig.opt_in(r#"{"workspace": false}"#).await;
    assert_eq!(rig.withheld().await.len(), 1);
    assert!(rig.call(json!({})).await.is_error);
    assert!(rig.images().is_empty());
}

#[tokio::test]
async fn a_deployment_that_pins_no_image_ignores_a_repository_that_has_no_opt_in() {
    let rig = Rig::run_pods().await;
    let reasons = rig.withheld().await;
    assert!(reasons[0].contains("no writable slot"), "{reasons:?}");
    assert!(rig.images().is_empty());
}

#[tokio::test]
async fn an_opt_in_and_no_devcontainer_json_runs_the_pinned_workspace_image_by_digest() {
    let rig = Rig::pinned().await;
    rig.opt_in(r#"{"workspace": true}"#).await;
    assert!(
        rig.withheld().await.is_empty(),
        "the opt-in offers the tool"
    );
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content.contains(&format!("image: {WORKSPACE}\n")),
        "{}",
        out.content
    );
    assert!(
        out.content.contains("file: .adam/environment.json"),
        "{}",
        out.content
    );
    assert!(
        out.content.contains("default dev container"),
        "{}",
        out.content
    );
    assert!(
        !out.content.contains("lifecycle"),
        "no command runs: {}",
        out.content
    );
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some(WORKSPACE.to_owned())),
        "the pod is made from the digest, never a tag"
    );
    let set = rig.fake.variables.get();
    assert!(
        set.last()
            .is_none_or(|(_, v)| v.as_ref().is_none_or(|v| v.is_empty())),
        "no variable is set"
    );
}

#[tokio::test]
async fn the_pinned_image_needs_no_repository_prefix() {
    let fake = FakeEnvironment::in_run_pods_pinned(None, &[], WORKSPACE);
    let rig = Rig::with(fake).await;
    rig.start_scratch().await;
    // No opt-in: the deployment allows no repository image, as before.
    assert!(rig.withheld().await[0].contains("RUN_POD_REPOSITORY_IMAGES"));
    rig.opt_in(r#"{"workspace": true}"#).await;
    assert!(rig.withheld().await.is_empty());
    assert!(!rig.call(json!({})).await.is_error);
    assert_eq!(rig.images().len(), 1);
}

#[tokio::test]
async fn the_repositorys_own_devcontainer_json_wins_over_the_opt_in() {
    let rig = Rig::pinned().await;
    rig.opt_in(r#"{"workspace": true}"#).await;
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    assert!(
        out.content.contains("image: ghcr.io/acme/dev:1"),
        "{}",
        out.content
    );
    assert!(!out.content.contains(WORKSPACE), "{}", out.content);
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some("ghcr.io/acme/dev:1".to_owned()))
    );
}

#[tokio::test]
async fn an_opt_in_on_a_deployment_that_pins_no_image_is_refused_naming_the_key() {
    for prefixes in [&["ghcr.io/acme/"][..], &[][..]] {
        let fake = FakeEnvironment::in_run_pods(None, prefixes);
        let rig = Rig::with(fake).await;
        rig.start_scratch().await;
        rig.opt_in(r#"{"workspace": true}"#).await;
        let reasons = rig.withheld().await;
        assert_eq!(reasons.len(), 1, "{reasons:?}");
        assert!(
            reasons[0].contains("RUN_POD_WORKSPACE_IMAGE"),
            "{}",
            reasons[0]
        );
        // A call that reaches the tool is refused the same way, and the pod is not touched.
        let out = rig.call(json!({})).await;
        assert!(out.is_error, "{}", out.content);
        assert!(
            out.content.contains("RUN_POD_WORKSPACE_IMAGE"),
            "{}",
            out.content
        );
        assert!(rig.images().is_empty());
    }
}

#[tokio::test]
async fn a_bad_pin_is_refused_at_the_call_naming_the_key() {
    // The coder refuses a bad value at startup (exit 78); an environment that hands one over anyway
    // never reaches a pod.
    for bad in ["ghcr.io/example/images/workspace:latest", "ws@sha256:abc"] {
        let fake = FakeEnvironment::in_run_pods_pinned(None, &["ghcr.io/acme/"], bad);
        let rig = Rig::with(fake).await;
        rig.start_scratch().await;
        rig.opt_in(r#"{"workspace": true}"#).await;
        let out = rig.call(json!({})).await;
        assert!(out.is_error, "{bad}: {}", out.content);
        assert!(
            out.content.contains("RUN_POD_WORKSPACE_IMAGE"),
            "{}",
            out.content
        );
        assert!(rig.images().is_empty(), "{bad}");
    }
}

#[tokio::test]
async fn an_opt_in_file_that_is_not_valid_is_refused_by_name() {
    let rig = Rig::pinned().await;
    rig.opt_in(r#"{"workspace": "yes"}"#).await;
    assert!(rig.withheld().await.is_empty(), "the call says why");
    let out = rig.call(json!({})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains(".adam/environment.json"),
        "{}",
        out.content
    );
    assert!(rig.images().is_empty());
}

#[tokio::test]
async fn off_goes_back_from_the_default_dev_container() {
    let rig = Rig::pinned().await;
    rig.opt_in(r#"{"workspace": true}"#).await;
    assert!(!rig.call(json!({})).await.is_error);
    assert!(!rig.call(json!({"off": true})).await.is_error);
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(None)
    );
}

#[tokio::test]
async fn a_changed_opt_in_or_a_new_devcontainer_json_takes_effect_at_the_next_tool_call() {
    let rig = Rig::pinned().await;
    rig.opt_in(r#"{"workspace": true}"#).await;
    assert!(!rig.call(json!({})).await.is_error);
    let before = rig.images().len();

    // The same file again changes nothing.
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.images().len(), before);

    // A devcontainer.json appears: it wins at the next call, and never by itself.
    rig.write_config(r#"{"image":"ghcr.io/acme/dev:1"}"#).await;
    assert_eq!(rig.images().len(), before);
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some("ghcr.io/acme/dev:1".to_owned()))
    );
}

#[tokio::test]
async fn an_opt_in_that_is_taken_back_fails_closed_and_leaves_the_pod_alone() {
    let rig = Rig::pinned().await;
    rig.opt_in(r#"{"workspace": true}"#).await;
    assert!(!rig.call(json!({})).await.is_error);
    let before = rig.images().len();
    rig.opt_in(r#"{"workspace": false}"#).await;
    let error = rig.fx.env.session(&rig.ctx).await.err().expect("refused");
    assert!(error.to_string().contains("no longer opts in"), "{error}");
    assert_eq!(rig.images().len(), before, "the pod is as it was");
}

const ONCE: &str = r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"echo run >> trace.txt"}"#;

#[tokio::test]
async fn a_restart_after_the_setup_does_not_run_it_again_and_the_plan_is_known_again() {
    let mut rig = Rig::run_pods().await;
    rig.write_config(ONCE).await;
    rig.fake.session.instance.set(Some("pod-1".to_owned()));
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    assert_eq!(rig.trace().await, "run\n");
    assert!(matches!(
        rig.record().await.map(|note| note.state),
        Some(adam_coder::tools::notes::SetupState::Done { instance: Some(ref i) }) if i == "pod-1"
    ));

    rig.restart();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(
        rig.trace().await,
        "run\n",
        "no double setup in the same pod"
    );
    // The environment was told the image again: a pod made later runs it.
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some("ghcr.io/acme/dev:1".to_owned()))
    );
    // The same call again says the same as before the restart.
    let again = rig.call(json!({"repo": "app"})).await;
    assert!(
        again.content.contains("already run in this pod"),
        "{}",
        again.content
    );
    assert_eq!(rig.trace().await, "run\n");

    // The pod is made again after the restart: the commands run once more, in it.
    rig.fake.session.instance.set(Some("pod-2".to_owned()));
    rig.fx.env.session(&rig.ctx).await.unwrap();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.trace().await, "run\nrun\n");
}

#[tokio::test]
async fn a_restart_in_the_middle_of_the_setup_makes_the_pod_again_and_sets_it_up_once() {
    let mut rig = Rig::run_pods().await;
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"if [ -e started ]; then echo run >> trace.txt; else touch started; sleep 30; fi"}"#,
    )
    .await;
    rig.fake.session.instance.set(Some("pod-1".to_owned()));
    rig.fake
        .instance_after_release
        .set(Some("pod-2".to_owned()));

    // The process dies while the command runs: its future is dropped.
    let call = rig.call(json!({"repo": "app"}));
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(3), call)
            .await
            .is_err(),
        "the call was still running"
    );
    assert!(rig.slot().await.join("started").exists());
    assert_eq!(
        rig.record().await.map(|note| note.state),
        Some(adam_coder::tools::notes::SetupState::Running {
            instance: Some("pod-1".to_owned())
        }),
        "the record says the commands began and did not pass"
    );

    rig.restart();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    let released = rig.fake.released.get();
    assert_eq!(
        released.len(),
        1,
        "the half-set-up pod was made again: {released:?}"
    );
    assert_eq!(rig.trace().await, "run\n", "set up once, in the new pod");
    assert_eq!(
        rig.record().await.map(|note| note.state),
        Some(adam_coder::tools::notes::SetupState::Done {
            instance: Some("pod-2".to_owned())
        })
    );
    // Nothing more runs, in this process or in another one that restarts again.
    rig.fx.env.session(&rig.ctx).await.unwrap();
    rig.restart();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.trace().await, "run\n");
    assert_eq!(rig.fake.released.get().len(), 1);
    // The environment was given the choice again after the pod was released (release forgets it).
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some("ghcr.io/acme/dev:1".to_owned()))
    );
}

#[tokio::test]
async fn a_restart_between_the_choice_and_the_first_command_runs_the_commands_once() {
    let mut rig = Rig::run_pods().await;
    rig.write_config(ONCE).await;
    rig.fake.session.instance.set(Some("pod-1".to_owned()));
    // The process dies after the choice is recorded and before any command began.
    let run = rig.ctx.run_id().to_string();
    let slot = rig.slot().await;
    let found = adam_workspace::devcontainer::read(&slot, None).unwrap();
    rig.fx
        .env
        .notes
        .update(&run, |notes| {
            notes.setup = Some(adam_coder::tools::notes::SetupNote {
                image: "ghcr.io/acme/dev:1".to_owned(),
                dir: slot.to_string_lossy().into_owned(),
                file: ".devcontainer/devcontainer.json".to_owned(),
                digest: found.digest.clone(),
                default_workspace: false,
                state: adam_coder::tools::notes::SetupState::Pending,
            });
        })
        .await
        .unwrap();
    rig.restart();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.trace().await, "run\n");
    assert!(
        rig.fake.released.get().is_empty(),
        "nothing had begun: no pod is thrown away"
    );
}

#[tokio::test]
async fn a_file_that_changed_while_the_coder_was_down_takes_effect_at_the_first_call_after_it() {
    let mut rig = Rig::run_pods().await;
    rig.write_config(ONCE).await;
    rig.fake.session.instance.set(Some("pod-1".to_owned()));
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    rig.write_config(
        r#"{"image":"ghcr.io/acme/dev:2","postCreateCommand":"echo two >> trace.txt"}"#,
    )
    .await;
    rig.restart();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some("ghcr.io/acme/dev:2".to_owned()))
    );
    assert_eq!(rig.trace().await, "run\ntwo\n");
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(rig.trace().await, "run\ntwo\n", "once");
}

#[tokio::test]
async fn a_file_that_is_refused_after_a_restart_fails_closed() {
    let mut rig = Rig::run_pods().await;
    rig.write_config(ONCE).await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    rig.write_config(r#"{"image":"docker.io/other/dev:1"}"#)
        .await;
    rig.restart();
    let Err(e) = rig.fx.env.session(&rig.ctx).await else {
        panic!("an image outside the prefixes is refused");
    };
    assert!(format!("{e}").contains("refused now"), "{e}");
    assert_eq!(rig.trace().await, "run\n");
}

#[tokio::test]
async fn going_off_clears_the_record_so_a_restart_brings_nothing_back() {
    let mut rig = Rig::run_pods().await;
    rig.write_config(ONCE).await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    assert!(!rig.call(json!({"off": true})).await.is_error);
    assert!(rig.record().await.is_none());
    let images = rig.images().len();
    rig.restart();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(
        rig.images().len(),
        images,
        "the environment was told nothing"
    );
    assert_eq!(rig.trace().await, "run\n");
}

#[tokio::test]
async fn a_restart_after_the_default_dev_container_knows_it_again() {
    let mut rig = Rig::pinned().await;
    rig.opt_in(r#"{"workspace": true}"#).await;
    assert!(!rig.call(json!({"repo": "app"})).await.is_error);
    assert!(rig.record().await.unwrap().default_workspace);
    rig.restart();
    rig.fx.env.session(&rig.ctx).await.unwrap();
    assert_eq!(
        rig.images().last().cloned().map(|(_, image)| image),
        Some(Some(WORKSPACE.to_owned()))
    );
    // The opt-in is taken back while the coder is down: the next call fails closed.
    std::fs::remove_file(rig.slot().await.join(".adam/environment.json")).unwrap();
    rig.restart();
    assert!(rig.fx.env.session(&rig.ctx).await.is_err());
}

#[tokio::test]
async fn a_run_whose_record_cannot_be_kept_refuses_the_setup_and_runs_nothing() {
    let rig = Rig::run_pods().await;
    rig.write_config(ONCE).await;
    // A directory where the run's notes file goes: nothing can be read or written there.
    let run = rig.ctx.run_id().to_string();
    std::fs::create_dir_all(rig.fx.root.join("coder").join(format!("{run}.json"))).unwrap();
    let out = rig
        .source
        .call(&rig.ctx, USE_REPOSITORY_ENVIRONMENT, json!({"repo": "app"}))
        .await;
    assert!(matches!(out, Some(Err(_))), "the call is refused");
    assert_eq!(rig.trace().await, "", "no command ran");
}
