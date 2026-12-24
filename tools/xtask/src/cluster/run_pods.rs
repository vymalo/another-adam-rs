//! Run pods against a real cluster (ADR 0019, ADR 0042): applies the chart's run-pod objects, the egress proxy and the
//! network policies, runs the cluster test of adam-env-kubernetes **as the coder's ServiceAccount**, so that the chart's
//! admission policy applies to what the test makes, and then shows what the network policies do to a run pod (`egress`)
//! and what the git sandbox can read (`sandbox`).
//!
//! The cluster's network plugin must **enforce NetworkPolicies**: kind's own, kindnet, does on the node image CI pins,
//! and the job FAILS where a policy is not enforced. A cluster known not to enforce them can say so with
//! `ADAM_TEST_CNI_MAY_IGNORE_POLICIES=1`: the checks that a connection is refused then warn instead of failing, and the
//! policies are shown to be valid and installed and not to be enforced.
//!
//! What this file proves:
//!
//! * the objects the chart renders for `runPods` apply, the quota and the admission policy take effect, and a run pod made
//!   from the chart's own template runs commands, is killed, swept when idle and released (the cluster test);
//! * a command in a run pod can be spoken to on stdin for minutes (the cluster test's last scenario: framed messages
//!   through adam-kube-exec, a silence of `ADAM_TEST_STDIO_SILENCE_SECS`, 90 s here, a 64 KiB message, then EOF or a kill);
//! * a run pod sees only its own run (ADR 0041): the volume is seeded with two runs, a mirror and another mirror, and the
//!   cluster test makes the pod of one run and looks at what it can see, read and write;
//! * the admission policy refuses a run pod that could read a Secret, that mounts the work volume whole, or whose images
//!   are not those the chart allows.
//!
//! What it does not prove: that the coder runs a task over a model through it, and nothing about a cluster whose plugin
//! does not enforce NetworkPolicy.
//!
//! The image is one small local image (docker/coder/test/run-pod.Dockerfile) that plays the run container, the coder's
//! image for the init container, for the egress proxy (with adam-egress built here and curl) and for the coder pod's two
//! containers (with adam-git-sandbox and adam-git built here), loaded into kind.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::kube::{Kube, WORK_CLAIM, ok, plain_pod, say, tail, with_claim};
use super::{egress, sandbox, template};
use crate::util::{Cmd, TempDir, env_or, root};

/// The model key of the coder's Secret. It opens nothing.
pub const MODEL_KEY: &str = "ci-model-key";
const REPOSITORY: &str = "adam-run-test";
const TAG: &str = "ci";
const MIRROR: &str = "/work/git/example.test/o/r.git";

/// The volume as the coder would have left it: a bare mirror with a worktree for each run (git picks the directory of each
/// in the mirror's worktrees/), a file only the second run has, its metadata, and a mirror of another repository. The last
/// line it prints is where git put the first run's directory in the mirror.
const SEED: &str = r#"
mirror=/work/git/example.test/o/r.git
mkdir -p /work/git/example.test/o /work/git/example.test/p /work/workspaces/kind-iso-a /work/workspaces/kind-iso-b /work/meta/kind-iso-b
git init -q --bare -b main "$mirror"
git init -q --bare -b main /work/git/example.test/p/other.git
git init -q -b main /tmp/seed
cd /tmp/seed
echo hi > README.md
git add README.md
git commit -qm seed
git push -q "$mirror" main
cd "$mirror"
git branch --no-track agent/kind-iso-a main
git branch --no-track agent/kind-iso-b main
git worktree add -q /work/workspaces/kind-iso-a/r agent/kind-iso-a
git worktree add -q /work/workspaces/kind-iso-b/r agent/kind-iso-b
echo private > /work/workspaces/kind-iso-b/r/private.txt
echo "{}" > /work/meta/kind-iso-b/r.json
sed -n "s/^gitdir: //p" /work/workspaces/kind-iso-a/r/.git
"#;

/// A seed script that stops at its first failure, with a git identity of its own.
pub fn seed_identity(script: &str) -> String {
    let who = ["AUTHOR", "COMMITTER"]
        .map(|who| format!("GIT_{who}_NAME=seed GIT_{who}_EMAIL=seed@example.test"))
        .join(" ");
    format!("set -eu\nexport HOME=/tmp GIT_CONFIG_GLOBAL=/dev/null {who}\n{script}")
}

/// The cluster test of adam-env-kubernetes against this cluster, as the coder's ServiceAccount. The caller adds the test's
/// name and its flags. `ADAM_TEST_REQUIRE_KUBERNETES` makes it fail instead of skipping.
pub fn cluster_test(
    kube: &Kube,
    coder: &Kube,
    work: &Path,
    more: &[(String, String)],
) -> Result<Cmd> {
    let template = work.join("pod.yaml");
    std::fs::write(&template, kube.pod_template()?).context("write the pod template")?;
    let cmd = Cmd::new("cargo")
        .args(["test", "--locked", "-p", "adam-env-kubernetes"])
        .args(["--test", "cluster"])
        .env("ADAM_TEST_KUBECONFIG", coder.config())
        .env("ADAM_TEST_KUBE_TEMPLATE", &template)
        .env("ADAM_TEST_KUBE_NAMESPACE", &kube.namespace)
        .env("ADAM_TEST_KUBE_INSTANCE", "coder")
        .env("ADAM_TEST_KUBE_WORKER", "ci-0")
        .env("ADAM_TEST_REQUIRE_KUBERNETES", "1");
    Ok(more
        .iter()
        .fold(cmd, |cmd, (name, value)| cmd.env(name, value)))
}

/// What the checks of the network and of the sandbox need.
pub struct Setup<'a> {
    pub kube: &'a Kube,
    pub coder: &'a Kube,
    pub repository: &'a str,
    pub tag: &'a str,
}

impl Setup<'_> {
    pub fn image(&self) -> String {
        format!("{}:{}", self.repository, self.tag)
    }
}

pub fn run() -> Result<()> {
    let kube = Kube::from_env();
    check(&kube).inspect_err(|_| kube.show_all())
}

fn check(kube: &Kube) -> Result<()> {
    let work = TempDir::new("run-pods")?;
    kube.check_version()?;
    build_images(work.path())?;

    say("the namespace, the volume the run pods mount at /work, and the model key's Secret");
    kube.make_claims(&[WORK_CLAIM])?;
    // The Secret the chart's ExternalSecret would make (<release>-coder is `coder` for the release `coder`).
    kube.apply_secret("coder", json!({"MODEL_API_KEY": MODEL_KEY}))?;
    let pin = |digit: &str| format!("{REPOSITORY}@sha256:{}", digit.repeat(64));
    let workspace = (pin("a"), pin("b"));
    apply_chart(kube, &workspace.0)?;
    let admin = seed(kube)?;

    say("the admission policy is in force");
    kube.check_admission_policies()?;
    std::thread::sleep(std::time::Duration::from_secs(3));

    say("the cluster test, as the coder's ServiceAccount (the policy is matched to it)");
    let coder = kube.as_coder(work.path())?;
    let env = [
        ("ADAM_TEST_KUBE_QUOTA_PODS", "4".into()),
        ("ADAM_TEST_KUBE_ISOLATION_MIRROR", MIRROR.into()),
        ("ADAM_TEST_KUBE_ISOLATION_ADMIN", admin),
        (
            "ADAM_TEST_KUBE_REPOSITORY_IMAGE",
            format!("{REPOSITORY}:repo"),
        ),
        ("ADAM_TEST_KUBE_REPOSITORY_PREFIX", format!("{REPOSITORY}:")),
        (
            "ADAM_TEST_STDIO_SILENCE_SECS",
            env_or("ADAM_TEST_STDIO_SILENCE_SECS", "90"),
        ),
    ]
    .map(|(name, value)| (name.to_string(), value));
    let cluster = cluster_test(kube, &coder, work.path(), &env)?
        .args(["--", "--nocapture"])
        .run();
    // The other checks run too: they say more about what is wrong.
    if cluster.is_err() {
        kube.show_all();
    }

    let setup = Setup {
        kube,
        coder: &coder,
        repository: REPOSITORY,
        tag: TAG,
    };
    // The cluster test returns while its last run pods still end, and the quota (4 pods) counts them.
    kube.wait_for_quota()?;
    let pod = template::run_pod(&kube.pod_template()?, egress::RUN_POD)?;
    kube.delete_pods(&egress::PODS)?;
    coder.create(&pod).context(
        "the admission policy or the quota refused the run pod made from the chart's template",
    )?;
    check_admission(&setup, &pod, &workspace)?;
    egress::check(&setup)?;
    sandbox::check(&setup)?;
    cluster.context("the cluster test failed (its output is above)")
}

fn build_images(work: &Path) -> Result<()> {
    say(
        "adam-egress, adam-git-sandbox and adam-git, built here (the chart runs the first as the proxy and the other two in the coder pod)",
    );
    Cmd::new("cargo")
        .args(["build", "--release", "--locked"])
        .args(["-p", "adam-egress", "-p", "adam-git-sandbox"])
        .run()?;
    let metadata: Value = serde_json::from_str(
        &Cmd::new("cargo")
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .output()?,
    )?;
    let target = metadata["target_directory"]
        .as_str()
        .context("cargo names no target directory")?;
    let mut build = Cmd::new("docker").args(["build", "-q", "-t"]);
    build = build.arg(format!("{REPOSITORY}:{TAG}"));
    for (context, binaries) in [
        ("egress", &["adam-egress"][..]),
        ("gitsandbox", &["adam-git-sandbox", "adam-git"]),
    ] {
        let dir = work.join(context);
        std::fs::create_dir(&dir)?;
        for name in binaries {
            std::fs::copy(Path::new(target).join("release").join(name), dir.join(name))
                .with_context(|| format!("copy {name}"))?;
        }
        build = build
            .arg("--build-context")
            .arg(format!("{context}={}", dir.display()));
    }

    say("the image of the run pods, of the proxy and of the coder pod, loaded into kind");
    build
        .args(["-f", "docker/coder/test/run-pod.Dockerfile"])
        .arg(root())
        .run()?;
    // The repository's image: the same image with a marker (the run pod moves to it, ADR 0052). A `COPY`, not a `RUN`:
    // the run container of a static image has no `/bin/sh`.
    let marked = work.join("repository");
    std::fs::create_dir(&marked)?;
    std::fs::write(marked.join("marker"), "repository\n")?;
    std::fs::write(
        marked.join("Dockerfile"),
        format!("FROM {REPOSITORY}:{TAG}\nCOPY marker /etc/adam-repository-image\n"),
    )?;
    Cmd::new("docker")
        .args(["build", "-q", "-t", &format!("{REPOSITORY}:repo")])
        .arg(&marked)
        .run()?;
    for tag in [TAG, "repo"] {
        Cmd::new("kind")
            .args(["load", "docker-image", &format!("{REPOSITORY}:{tag}")])
            .args(["--name", &env_or("KIND_NAME", "kind")])
            .run()?;
    }
    Ok(())
}

/// The run pods' objects and the egress proxy. `image.*` is the coder's image, which the proxy runs too: the local image
/// has adam-egress in it.
fn apply_chart(kube: &Kube, workspace: &str) -> Result<()> {
    say("the chart's run-pod objects and the egress proxy");
    let render = template::values(&kube.namespace, REPOSITORY, TAG)
        .set(&format!(
            "runPods.repositoryImages.allowedPrefixes={{{REPOSITORY}:}}"
        ))
        .set(&format!("runPods.workspaceImage={workspace}"))
        .set("runPods.quota.pods=4")
        .template()?;
    if !render.success() {
        bail!("the chart did not render: {}", tail(&render.stderr, 700));
    }
    kube.apply(&template::objects(&render.stdout, |kind, name| {
        template::is_run_pod_kind(kind)
            || ["Deployment", "PodDisruptionBudget"].contains(&kind)
            || ["NetworkPolicy", "Service"].contains(&kind)
                && (name.ends_with("run-pods") || name.ends_with("-egress"))
    }))?;
    let proxy = format!("deployment/{}", egress::PROXY);
    kube.run(&["rollout", "status", &proxy, "--timeout=240s"]).context(
        "the egress proxy did not become ready (its probes are on the node's path to the pod, which a NetworkPolicy must not cut)",
    )?;
    Ok(())
}

/// Seeds the volume with two runs of one mirror, the second's metadata and another mirror, and gives the first run's
/// worktree directory in the mirror.
fn seed(kube: &Kube) -> Result<String> {
    say(
        "the volume's content for the isolation check: two runs of one mirror, the second's metadata, another mirror",
    );
    kube.delete_pods(&["seed"])?;
    let pod = plain_pod(
        "seed",
        "seed",
        &format!("{REPOSITORY}:{TAG}"),
        &["sleep", "600"],
    );
    kube.apply_object(&with_claim(pod, WORK_CLAIM, "/work"))?;
    kube.wait_ready("seed", 180)?;
    let out = kube.exec("seed", "seed", &["sh", "-c", &seed_identity(SEED)])?;
    if !out.success() {
        bail!(
            "the volume could not be seeded: {}",
            tail(&out.combined(), 700)
        );
    }
    kube.delete_pods(&["seed"])?;
    let admin = out.stdout.lines().last().unwrap_or_default().to_string();
    let worktrees = format!("{MIRROR}/worktrees/");
    if admin.strip_prefix(&worktrees).is_none_or(str::is_empty) {
        bail!("unexpected worktree directory in the mirror: {admin}");
    }
    say(format!(
        "the first run's worktree directory in the mirror is {admin}"
    ));
    Ok(admin)
}

/// What a run pod must not be, asked of the API server with a server-side dry run as the coder's ServiceAccount: nothing is
/// pulled or started. Each is the pod that was admitted, with one change.
fn check_admission(setup: &Setup, pod: &str, workspace: &(String, String)) -> Result<()> {
    let refused = |what: &str, pod: &str, rule: &str| -> Result<()> {
        match setup.coder.dry_run(pod) {
            Ok(()) => bail!("{what}: the pod was ADMITTED"),
            Err(e) if format!("{e:#}").contains(rule) => {
                ok(format!("{what} is refused by the policy"));
                Ok(())
            }
            Err(e) => Err(e.context(format!("{what}: refused, but not by the rule \"{rule}\""))),
        }
    };
    let named = |name: &str| {
        template::replace_once(
            pod,
            &format!("  name: {}\n  labels:\n", egress::RUN_POD),
            &format!("  name: {name}\n  labels:\n"),
        )
    };

    say(
        "refused: a run pod that references a Secret (secretKeyRef, envFrom secretRef, a Secret volume)",
    );
    let secret = named("secret-check")?;
    // The container already has an `env:` list; a second `env:` key would be overridden by the later one.
    for (what, marker, add) in [
        (
            "a secretKeyRef in an env variable",
            "      env:\n",
            "        - name: CANARY\n          valueFrom:\n            secretKeyRef: {name: coder, key: MODEL_API_KEY}\n",
        ),
        (
            "an envFrom of a Secret",
            "  containers:\n    - name: run\n",
            "      envFrom:\n        - secretRef: {name: coder}\n",
        ),
        (
            "a Secret volume",
            "  volumes:\n",
            "    - name: canary\n      secret: {secretName: coder}\n",
        ),
    ] {
        refused(
            what,
            &template::insert_after(&secret, marker, add)?,
            "no Secret",
        )?;
    }

    say("refused: a run pod that mounts the work volume without a subPath");
    let sub_path = format!("          subPath: {}\n", egress::RUN_POD);
    refused(
        "a work mount without a subPath",
        &template::replace_once(&named("whole-check")?, &sub_path, "")?,
        "with a subPath on every mount",
    )?;

    // ADR 0052, slice 7c: the pin is a placeholder digest of the local image's name, and the other a second digest of it.
    say(
        "the workspace image: the policy admits the pin for the run container, and no other digest or container",
    );
    let image = named("image-check")?;
    let (pin, other) = workspace;
    setup
        .coder
        .dry_run(&template::with_image(&image, "run", pin)?)
        .context("the run container with the pinned workspace image must be admitted")?;
    ok("the run container with the pinned workspace image is admitted");
    let rule = "uses only the images the chart allows";
    refused(
        "the run container with another digest of the pinned image's name",
        &template::with_image(&image, "run", other)?,
        rule,
    )?;
    refused(
        "the init container with the pinned workspace image (the run container alone may have it)",
        &template::with_image(&image, "tools", pin)?,
        rule,
    )
}
