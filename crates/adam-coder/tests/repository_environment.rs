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
        r#"{"image":"ghcr.io/acme/dev:1","postCreateCommand":"true","containerEnv":{"ADAM_SENTINEL":"from-the-repository"},"remoteEnv":{"HOME":"/tmp/x"}}"#,
    )
    .await;
    let out = rig.call(json!({"repo": "app"})).await;
    assert!(!out.is_error, "{}", out.content);
    let specs = rig.fake.session.specs.get();
    let spec = specs.last().expect("the command was prepared");
    assert!(
        spec.env.is_empty(),
        "no variable of the repository: {:?}",
        spec.env
    );
    for name in ["GITHUB_TOKEN", "MODEL_API_KEY", "DATABASE_URL"] {
        assert!(
            spec.hide.iter().any(|hidden| hidden == name),
            "{name} is hidden"
        );
    }
    assert!(!spec.background, "it ends with its call");
    assert!(
        out.content.contains("containerEnv") && out.content.contains("remoteEnv"),
        "still listed as ignored: {}",
        out.content
    );
}
