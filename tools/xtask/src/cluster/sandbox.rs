//! The git sandbox is a container with nothing secret in it (ADR 0041, open decision 6; issue #118).
//!
//! git runs what a repository's configuration names, so it must run where nothing secret is readable. The pod asked is the
//! chart's own: its StatefulSet is rendered with run pods on and a GitHub App (so the key is a Secret volume of the coder
//! container, as in production), converted to a pod, and the coder container's command is replaced by a sleep, because the
//! real coder needs a database and a model. Everything else is the chart's: the environment (the model key, a bearer token
//! and the database URL from Secrets), the volumes, the projected token, the security contexts, the sandbox container and
//! its probes. The secrets are canaries made for this run. What it proves:
//!
//! * the pod does not automount a token and does not share a process namespace, and the sandbox container has no Secret or
//!   projected volume, no variable from a Secret, no token or key file, none of the canaries in its environment, and sees
//!   no process of the coder container; the coder container has them all (the controls);
//! * a git command through the socket from the coder container works (a commit), and both containers see the change;
//! * the vector: a scratch project whose own .git/config names a `filter.x.clean` and a `core.fsmonitor` that write what
//!   they can read to a marker file. `adam-git add -A` through the socket runs them IN THE SANDBOX, and the marker holds
//!   none of the secrets; the same repository added by plain git in the coder container (the control) reads all of them.
//!
//! Nothing here prints a canary, a token or an environment: a failure says which secret was found and where, never its
//! value.

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::{Value, json};

use super::kube::{ok, say, tail};
use super::run_pods::{MODEL_KEY, Setup};
use super::template;
use crate::util::{Captured, Cmd, read};

const POD: &str = "sandbox-check";
const TOKEN_DIR: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
const APP_KEY: &str = "/var/run/secrets/github-app/private-key.pem";
/// What makes the project of the vector. It runs in the coder container, where there is no cargo.
const VECTOR: &str = "deploy/coder/tests/git-sandbox-vector.sh";

/// A secret of the coder container: the name a failure prints, and the value it never does.
struct Secret {
    name: &'static str,
    value: String,
}

/// The secrets of the coder container.
struct Secrets(Vec<Secret>);

impl Secrets {
    /// Fails, with the name of the secret, when the text holds one.
    fn none_in(&self, text: &str, what: &str) -> Result<()> {
        match self.0.iter().find(|s| text.contains(&s.value)) {
            Some(found) => bail!(
                "{what} holds the {} (a secret of the coder container)",
                found.name
            ),
            None => Ok(()),
        }
    }

    /// Fails when the text lacks one: a check that it is absent elsewhere would prove nothing.
    fn all_in(&self, text: &str, what: &str) -> Result<()> {
        match self.0.iter().find(|s| !text.contains(&s.value)) {
            Some(lost) => bail!(
                "{what} does not hold the {}, so a check that it is absent from the sandbox's would prove nothing",
                lost.name
            ),
            None => Ok(()),
        }
    }
}

struct Pod<'a> {
    setup: &'a Setup<'a>,
    /// The path of the sandbox's socket, as the coder's adam.yaml has it.
    socket: String,
}

impl Pod<'_> {
    fn exec(&self, container: &str, args: &[&str]) -> Result<Captured> {
        self.setup.kube.exec(POD, container, args)
    }

    /// The standard output of a command that must succeed. Its error says what failed and shows no output.
    fn must(&self, container: &str, args: &[&str], or: &str) -> Result<String> {
        let out = self.exec(container, args)?;
        if !out.success() {
            bail!("{or} (exit {})", out.code.unwrap_or(-1));
        }
        Ok(out.stdout)
    }

    fn coder(&self, args: &[&str], or: &str) -> Result<String> {
        self.must("coder", args, or)
    }

    fn sandbox(&self, args: &[&str], or: &str) -> Result<String> {
        self.must("git-sandbox", args, or)
    }

    /// A line of shell in the coder container, for adam-git: the relay reads its socket from its environment only. The
    /// coder reads it from adam.yaml, so this names it the way the chart's startup probe does.
    fn adam_git(&self, script: &str, or: &str) -> Result<String> {
        let socket = format!("GIT_SANDBOX_SOCKET={}", self.socket);
        self.coder(&["env", &socket, "sh", "-c", script], or)
    }
}

pub fn check(setup: &Setup) -> Result<()> {
    let kube = setup.kube;
    say("the git sandbox: the chart's coder pod, with canaries for its secrets");
    let id = random_id()?;
    let app_key = format!("canary-app-private-key-{id}");
    let bearer = format!("canary-a2a-bearer-{id}");
    let database = format!("postgresql://canary-user:canary-db-password-{id}@db.invalid:5432/adam");
    kube.apply_secret("ci-app-key", json!({"private-key.pem": app_key}))?;
    kube.apply_secret("ci-database", json!({"uri": database}))?;
    // The Secret the ExternalSecret would make has the model key already; the coder reads the bearer token from it too.
    kube.apply_secret(
        "coder",
        json!({"MODEL_API_KEY": MODEL_KEY, "A2A_BEARER_TOKENS": bearer}),
    )?;
    let live = start(setup)?;
    ok(
        "the chart's coder pod runs: the git sandbox started (its startup probe, an adam-git --version through the socket, passed) and then the coder container",
    );

    say("the pod, as the cluster holds it: no token for the sandbox, no process namespace shared");
    // ADR 0099 C4: the coder reads the socket from adam.yaml, the ConfigMap mounted at /etc/adam/adam.yaml.
    let path = r"jsonpath={.data.adam\.yaml}";
    let config = kube.run(&["get", "configmap", "coder-config", "-o", path])?;
    let faults = shape_faults(&live, &config);
    if !faults.is_empty() {
        bail!(
            "the coder pod is not shaped as the sandbox needs:\n{}",
            faults.join("\n")
        );
    }
    let socket =
        file_socket(&config).context("the coder-config ConfigMap names no git_sandbox.socket")?;
    ok(
        "no shareProcessNamespace, no automounted token, no token volume injected, and the sandbox mounts only the work volume, its socket directory and its /tmp (no Secret, no projected volume, no variable from a Secret); the token and the key are the coder container's alone",
    );
    let pod = Pod { setup, socket };

    say("the controls: the coder container has the token, the key and the canaries");
    check_coder(
        &pod,
        &app_key,
        &[
            ("MODEL_API_KEY", MODEL_KEY),
            ("A2A_BEARER_TOKENS", &bearer),
            ("DATABASE_URL", &database),
        ],
    )?;
    let token = pod.coder(
        &["cat", &format!("{TOKEN_DIR}/token")],
        "cannot read the token",
    )?;
    let secret = |name, value: &str| Secret {
        name,
        value: value.trim().to_string(),
    };
    let secrets = Secrets(vec![
        secret("token", &token),
        secret("App's key", &app_key),
        secret("model key", MODEL_KEY),
        secret("bearer token", &bearer),
        secret("database URL", &database),
    ]);
    if secrets.0.iter().any(|s| s.value.is_empty()) {
        bail!("a secret is empty, so looking for it would prove nothing");
    }

    check_sandbox(&pod, &secrets)?;
    check_commit(&pod)?;
    check_vector(&pod, &secrets)?;

    let log = kube.run(&["logs", POD, "-c", "git-sandbox", "--tail=-1"])?;
    for subcommand in ["add", "commit"] {
        if !log.contains(&format!(r#""subcommand":"{subcommand}""#)) {
            bail!("the sandbox's log has no line for the {subcommand} it ran");
        }
    }
    secrets.none_in(&log, "the sandbox's log")?;
    ok(
        "the sandbox's log has a line for the commands it ran (the subcommand and the directory, never an argument) and no secret",
    );

    say("clean up what the sandbox checks made");
    let made = [
        "rm",
        "-rf",
        "/work/sandbox-check",
        "/work/sandbox-vector",
        "/tmp/git-sandbox-vector.sh",
    ];
    pod.coder(&made, "cannot remove what the checks made")?;
    kube.run(&["delete", "pod", POD, "--wait=false"]).map(drop)
}

/// Sixteen hex digits no other run has.
fn random_id() -> Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 8];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .context("read random bytes for the canaries")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Starts the chart's coder pod, and gives it as the cluster holds it.
fn start(setup: &Setup) -> Result<Value> {
    let kube = setup.kube;
    let render = template::values(&kube.namespace, setup.repository, setup.tag)
        .sets(&["github.auth=app", "github.app.id=1"])
        .sets(&[
            "github.app.owners={acme}",
            "github.app.privateKeySecret=ci-app-key",
        ])
        .sets(&["githubMcp.enabled=false", "database.enabled=false"])
        .set("database.existingSecret.name=ci-database")
        .only("templates/statefulset.yaml")
        .template()?;
    if !render.success() {
        bail!(
            "the chart did not render its StatefulSet: {}",
            tail(&render.stderr, 700)
        );
    }
    let read = Cmd::new("kubectl")
        .args(["create", "--dry-run=client", "-o", "json", "-f", "-"])
        .stdin_text(render.stdout)
        .capture()?;
    if !read.success() {
        bail!(
            "kubectl could not read the rendered StatefulSet: {}",
            tail(&read.stderr, 700)
        );
    }
    let pod = sleeping_pod(&serde_json::from_str(&read.stdout)?)?;
    kube.delete_pods(&[POD])?;
    kube.apply_object(&pod)
        .context("the cluster refused the chart's coder pod")?;
    kube.wait_ready(POD, 240).context(
        "the sandbox's startup probe runs adam-git --version through the relay, in the work volume's root",
    )?;
    Ok(serde_json::from_str(
        &kube.run(&["get", "pod", POD, "-o", "json"])?,
    )?)
}

/// The pod of the StatefulSet, whose coder container sleeps.
fn sleeping_pod(stateful_set: &Value) -> Result<Value> {
    let template = &stateful_set["spec"]["template"];
    let mut spec = template["spec"].clone();
    let names = |list: &Value| -> Vec<String> {
        let all = list.as_array().into_iter().flatten();
        all.filter_map(|c| c["name"].as_str().map(String::from))
            .collect()
    };
    let (containers, inits) = (names(&spec["containers"]), names(&spec["initContainers"]));
    if containers != ["coder"] || inits != ["git-sandbox"] {
        bail!(
            "the chart's coder pod is not a coder container and a git-sandbox init container: containers {containers:?}, init containers {inits:?}"
        );
    }
    let coder = spec["containers"][0]
        .as_object_mut()
        .context("the coder container is no object")?;
    for key in ["args", "startupProbe", "livenessProbe", "readinessProbe"] {
        coder.remove(key);
    }
    coder.insert("command".into(), json!(["tini", "--", "sleep", "infinity"]));
    spec["terminationGracePeriodSeconds"] = json!(5);
    Ok(json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {"name": POD, "labels": template["metadata"]["labels"]},
        "spec": spec,
    }))
}

/// `git_sandbox.socket` in the rendered adam.yaml: a top-level map and its child, as the chart renders them.
fn file_socket(config: &str) -> Option<String> {
    config
        .lines()
        .skip_while(|line| line.trim_end() != "git_sandbox:")
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with(' '))
        .find_map(|line| line.strip_prefix("  socket:"))
        .map(|value| value.trim().trim_matches('"').to_string())
        .filter(|value| !value.is_empty())
}

/// The entry of a list of objects with this name.
fn named<'a>(list: &'a Value, name: &str) -> &'a Value {
    list.as_array()
        .and_then(|all| all.iter().find(|v| v["name"] == name))
        .unwrap_or(&Value::Null)
}

/// What is wrong with the shape of the coder pod: nothing, when the sandbox can hold no secret and the coder can.
fn shape_faults(pod: &Value, config: &str) -> Vec<String> {
    fn all(value: &Value) -> impl Iterator<Item = &Value> {
        value.as_array().into_iter().flatten()
    }
    let spec = &pod["spec"];
    let mut bad: Vec<String> = Vec::new();
    let mut must = |good: bool, or: String| {
        if !good {
            bad.push(or);
        }
    };
    for flag in ["shareProcessNamespace", "hostPID", "hostIPC", "hostNetwork"] {
        must(spec[flag] != true, format!("the pod sets {flag}"));
    }
    must(
        spec["automountServiceAccountToken"] == false,
        "the pod automounts the service-account token: every container would have it".into(),
    );
    for volume in all(&spec["volumes"]) {
        let name = volume["name"].as_str().unwrap_or("");
        must(
            !name.starts_with("kube-api-access-"),
            format!("the API server added a token volume of its own: {name}"),
        );
    }

    let coder = named(&spec["containers"], "coder");
    let sandbox = named(&spec["initContainers"], "git-sandbox");
    must(
        sandbox["restartPolicy"] == "Always",
        "the sandbox is not a native sidecar".into(),
    );
    must(
        all(&sandbox["envFrom"]).next().is_none(),
        "the sandbox has envFrom".into(),
    );
    for variable in all(&sandbox["env"]) {
        must(
            variable["valueFrom"].is_null(),
            format!(
                "the sandbox's variable {} comes from elsewhere",
                variable["name"]
            ),
        );
    }
    must(
        sandbox["securityContext"]["readOnlyRootFilesystem"] == true,
        "the sandbox's root file system is writable".into(),
    );

    // What each container may mount of the kinds that carry a secret or a credential: the coder alone.
    let volume_of = |mount: &Value| named(&spec["volumes"], mount["name"].as_str().unwrap_or(""));
    for container in all(&spec["containers"]).chain(all(&spec["initContainers"])) {
        for mount in all(&container["volumeMounts"]) {
            let carries = ["secret", "projected", "configMap", "downwardAPI"]
                .iter()
                .any(|kind| !volume_of(mount)[kind].is_null());
            must(
                container["name"] == "coder" || !carries,
                format!(
                    "{} mounts {}, which carries a secret",
                    container["name"], mount["name"]
                ),
            );
        }
    }
    let allowed = [
        ("git-sandbox", "emptyDir"),
        ("git-sandbox-tmp", "emptyDir"),
        ("work", "persistentVolumeClaim"),
    ];
    let mut mounts: Vec<&Value> = all(&sandbox["volumeMounts"]).collect();
    mounts.sort_by_key(|m| m["name"].as_str());
    must(
        mounts.len() == allowed.len()
            && mounts.iter().zip(allowed).all(|(mount, (name, kind))| {
                mount["name"] == name && !volume_of(mount)[kind].is_null()
            }),
        "the sandbox's mounts are not exactly work, its socket directory and its /tmp".into(),
    );

    let at = |container: &Value, name: &str| {
        named(&container["volumeMounts"], name)["mountPath"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    must(
        at(coder, "kube-api-access") == TOKEN_DIR,
        "the coder container does not mount the projected token where the in-cluster client reads it".into(),
    );
    must(
        at(coder, "github-app") == "/var/run/secrets/github-app",
        "the coder container does not mount the App's key".into(),
    );
    must(
        at(coder, "work") == "/work" && at(sandbox, "work") == "/work",
        "the work volume is not at /work in both containers".into(),
    );
    let config_mount =
        all(&coder["volumeMounts"]).find(|m| m["mountPath"] == "/etc/adam/adam.yaml");
    must(
        config_mount.is_some_and(|m| volume_of(m)["configMap"]["name"] == "coder-config"),
        "the coder container does not mount the coder-config ConfigMap at /etc/adam/adam.yaml"
            .into(),
    );
    // A variable overrides the file (ADR 0099), so the socket the coder uses is the variable's when one is set.
    let variable = |container: &Value, name: &str| {
        named(&container["env"], name)["value"]
            .as_str()
            .map(String::from)
    };
    let socket = variable(coder, "GIT_SANDBOX_SOCKET").or_else(|| file_socket(config));
    let listens = variable(sandbox, "GIT_SANDBOX_LISTEN");
    must(
        socket.is_some() && socket == listens,
        format!(
            "the coder's git_sandbox.socket ({socket:?}) is not the sandbox's GIT_SANDBOX_LISTEN ({listens:?})"
        ),
    );
    let status = named(&pod["status"]["initContainerStatuses"], "git-sandbox");
    must(
        status["restartCount"] == 0 && status["ready"] == true,
        "the sandbox restarted, or it is not ready".into(),
    );
    bad
}

/// The coder container has what the sandbox must not have.
fn check_coder(pod: &Pod, app_key: &str, variables: &[(&str, &str)]) -> Result<()> {
    let namespace = &pod.setup.kube.namespace;
    let says = pod.coder(
        &["cat", &format!("{TOKEN_DIR}/namespace")],
        "the coder container has no namespace file",
    )?;
    if says.trim() != namespace {
        bail!("the coder container's namespace file is not {namespace}");
    }
    pod.coder(
        &["test", "-s", &format!("{TOKEN_DIR}/ca.crt")],
        "the coder container has no CA file",
    )?;
    let ask = r#"curl -sS -m 20 --cacert "$1/ca.crt" -H "Authorization: Bearer $(cat "$1/token")" -o /dev/null -w "%{http_code}" "https://kubernetes.default.svc/api/v1/namespaces/$2/pods""#;
    let status = pod.coder(
        &["sh", "-c", ask, "sh", TOKEN_DIR, namespace],
        "the coder container could not reach the API server with its token",
    )?;
    if status != "200" {
        bail!("the API server did not accept the coder container's projected token: {status}");
    }
    ok(format!(
        "the coder container's projected token is accepted by the API server (it can list pods in {namespace}), with its CA and namespace beside it: what an in-cluster client reads"
    ));
    if pod
        .coder(&["cat", APP_KEY], "the coder container has no App key")?
        .trim()
        != app_key
    {
        bail!("the coder container does not hold the App's key volume");
    }
    let env = pod.coder(&["env"], "env failed in the coder container")?;
    for (name, value) in variables {
        if !env.lines().any(|line| line == format!("{name}={value}")) {
            bail!("the coder container lacks {name}");
        }
    }
    ok(
        "the coder container holds the key file, MODEL_API_KEY, A2A_BEARER_TOKENS and DATABASE_URL: the secrets of the real coder",
    );
    Ok(())
}

/// The mount points in the text of /proc/self/mountinfo.
fn mount_points(info: &str) -> impl Iterator<Item = &str> {
    info.lines().filter_map(|line| line.split(' ').nth(4))
}

/// The pid and the command line of every process a container can see, one per line.
const PROCESSES: &str = r#"for p in /proc/[0-9]*; do printf "%s " "${p#/proc/}"; tr "\0" " " < "$p/cmdline"; echo; done"#;

/// Whether the first process of a list is this command.
fn first_is(processes: &str, command: &str) -> bool {
    processes
        .lines()
        .any(|line| line.starts_with("1 ") && line.contains(command))
}

fn check_sandbox(pod: &Pod, secrets: &Secrets) -> Result<()> {
    say("the sandbox container holds nothing secret and sees nothing of the coder");
    pod.sandbox(
        &[
            "sh",
            "-c",
            r#"test ! -e "$1/token" && test ! -e "$2" && test -z "$(find /run/secrets /var/run/secrets -type f 2>/dev/null)""#,
            "sh",
            TOKEN_DIR,
            APP_KEY,
        ],
        "the sandbox container has a token, a key or a file under /run/secrets",
    )?;
    let read_mounts = ["cat", "/proc/self/mountinfo"];
    let mounts = pod.sandbox(&read_mounts, "cannot read the sandbox's mounts")?;
    let secret_mount = |at: &&str| {
        ["secrets", "serviceaccount", "github-app", "run-pod"]
            .iter()
            .any(|part| at.contains(part))
            || at.starts_with("/cache")
            || at.starts_with("/etc/adam")
    };
    let found: Vec<&str> = mount_points(&mounts).filter(secret_mount).collect();
    if !found.is_empty() || mount_points(&mounts).next().is_none() {
        bail!("the sandbox has mounts of secrets, tokens or the pod template: {found:?}");
    }
    // /var/run is a link to /run in the image, so the mount points are listed under /run/secrets.
    let mounts = pod.coder(&read_mounts, "cannot read the coder's mounts")?;
    for part in [
        "/secrets/kubernetes.io/serviceaccount",
        "/secrets/github-app",
    ] {
        if !mount_points(&mounts).any(|at| at.ends_with(part)) {
            bail!(
                "the coder container has no mount at {part}, so the sandbox's lacking one proves nothing"
            );
        }
    }
    ok(
        "the sandbox has no token file, no key, nothing under /run/secrets and no mount of a secret, a projected volume or the pod template (the coder container has the token and key mounts)",
    );

    let env = pod.sandbox(&["env"], "env failed in the sandbox container")?;
    for name in [
        "MODEL_API_KEY",
        "A2A_BEARER_TOKENS",
        "DATABASE_URL",
        "GITHUB_APP_ID",
        "GITHUB_APP_PRIVATE_KEY_PATH",
        "GITHUB_TOKEN",
    ] {
        if env
            .lines()
            .any(|line| line.starts_with(&format!("{name}=")))
        {
            bail!("the sandbox's environment has {name}");
        }
    }
    secrets.none_in(&env, "the sandbox's environment")?;
    ok(
        "the sandbox's environment has none of MODEL_API_KEY, A2A_BEARER_TOKENS, DATABASE_URL or the App's settings, and none of the canaries or the token",
    );

    let list = ["sh", "-c", PROCESSES];
    let own = pod.sandbox(&list, "cannot list the sandbox's processes")?;
    let coders = pod.coder(&list, "cannot list the coder container's processes")?;
    if !first_is(&own, "tini -- adam-git-sandbox") {
        bail!(
            "the first process of the sandbox is not its own tini and server (a shared process namespace would show the pause process)"
        );
    }
    if own.contains("infinity") {
        bail!("the sandbox sees the coder container's processes");
    }
    if !first_is(&coders, "tini -- sleep infinity") {
        bail!("the coder container's first process is not its own");
    }
    if coders.contains("adam-git-sandbox") {
        bail!("the coder container sees the sandbox's processes");
    }
    ok(
        "the sandbox's process 1 is its own 'tini -- adam-git-sandbox' and it sees no process of the coder container (and the coder container, no process of the sandbox's): two PID namespaces",
    );
    Ok(())
}

fn check_commit(pod: &Pod) -> Result<()> {
    say("a git command through the socket works, and its effects are seen from both containers");
    const REPO: &str = "/work/sandbox-check/repo";
    pod.adam_git(
        "cd /work && rm -rf sandbox-check && mkdir sandbox-check && adam-git init -q -b main sandbox-check/repo",
        "adam-git init through the socket failed",
    )?;
    let in_repo = |script: &str| format!("cd {REPO} && {script}");
    let identity = "GIT_AUTHOR_NAME=ci GIT_AUTHOR_EMAIL=ci@example.test GIT_COMMITTER_NAME=ci GIT_COMMITTER_EMAIL=ci@example.test";
    pod.adam_git(
        &in_repo(&format!(
            r#"printf "hello\n" > a.txt && adam-git add a.txt && {identity} adam-git commit -q -m "through the sandbox""#
        )),
        "adam-git add and commit through the socket failed",
    )?;
    let through = pod.adam_git(
        &in_repo("adam-git rev-parse HEAD"),
        "adam-git rev-parse failed",
    )?;
    let through = through.trim();
    let same = |what: &str, got: String, want: &str| -> Result<()> {
        if want.is_empty() || got.trim() != want {
            bail!("{what}: '{}', want '{want}'", got.trim());
        }
        Ok(())
    };
    same(
        "the commit in the sandbox is not the one seen through the socket",
        pod.sandbox(
            &["git", "-C", REPO, "rev-parse", "HEAD"],
            "git in the sandbox cannot read the repository",
        )?,
        through,
    )?;
    same(
        "adam-git log does not show the commit",
        pod.adam_git(
            &in_repo("adam-git log -1 --format=%s"),
            "adam-git log failed",
        )?,
        "through the sandbox",
    )?;
    same(
        "the coder container does not see the commit the sandbox made",
        pod.coder(
            &["git", "-C", REPO, "cat-file", "-t", through],
            "git in the coder container failed",
        )?,
        "commit",
    )?;
    same(
        "the sandbox does not see the file the coder container wrote",
        pod.sandbox(
            &["cat", &format!("{REPO}/a.txt")],
            "the sandbox cannot read the file",
        )?,
        "hello",
    )?;
    same(
        "the sandbox writes as another user than the coder",
        pod.sandbox(
            &["stat", "-c", "%u", &format!("{REPO}/.git/HEAD")],
            "stat failed",
        )?,
        pod.coder(&["id", "-u"], "id failed")?.trim(),
    )?;
    same(
        "adam-git outside the work volume's root was not refused with exit 77",
        pod.adam_git(
            "cd /tmp && adam-git status >/dev/null 2>&1; echo $?",
            "the shell failed",
        )?,
        "77",
    )?;
    ok(
        "adam-git init, add, commit, rev-parse and log through the socket work from the coder container; the commit is the same in both containers, the files are the same user's, and a directory outside /work is refused",
    );
    Ok(())
}

fn check_vector(pod: &Pod, secrets: &Secrets) -> Result<()> {
    say(
        "the vector: a repository whose own configuration runs a program, added through the sandbox and, as the control, by plain git in the coder container",
    );
    const BASE: &str = "/work/sandbox-vector";
    let copied = pod
        .setup
        .kube
        .cmd()
        .args(["exec", "-i", POD, "-c", "coder", "--"])
        .args(["sh", "-c", "cat > /tmp/git-sandbox-vector.sh"])
        .stdin_text(read(VECTOR)?)
        .capture()?;
    if !copied.success() {
        bail!(
            "cannot copy the vector script into the coder container: {}",
            copied.stderr.trim()
        );
    }
    pod.coder(&["rm", "-rf", BASE], "cannot clear the vector's directory")?;
    for name in ["via-sandbox", "via-coder"] {
        let dir = format!("{BASE}/{name}");
        pod.coder(
            &["sh", "/tmp/git-sandbox-vector.sh", &dir],
            "cannot make the repository of the vector",
        )?;
    }
    // The relay carries no hardening: the coder's own git commands name core.fsmonitor=false and the like, and the
    // configuration is still not stopped from running a filter.
    let git = format!("adam-git -C {BASE}/via-sandbox/repo");
    pod.adam_git(
        &format!("cd /work && {git} status --porcelain && {git} add -A && {git} diff --cached --stat"),
        "git status, add and diff through the sandbox failed on the repository whose configuration names a program",
    )?;
    let plain = format!(
        r#"cd {BASE}/via-coder/repo && env -i PATH="$PATH" HOME=/tmp GIT_CONFIG_GLOBAL=/dev/null git add -A"#
    );
    pod.coder(
        &["sh", "-c", &plain],
        "git add -A in the coder container failed on the control repository",
    )?;
    let marker = |name: &str, or: &str| pod.coder(&["cat", &format!("{BASE}/{name}/marker")], or);
    let sandboxed = marker(
        "via-sandbox",
        "the program the configuration names left no marker: it did not run through the sandbox at all, so nothing was tried",
    )?;
    let control = marker(
        "via-coder",
        "the control left no marker: plain git did not run the program",
    )?;

    if !ran_under(&control, "tini -- sleep infinity") {
        bail!("the control did not run in the coder container");
    }
    secrets.all_in(
        &control,
        "the control's marker (the program run by plain git in the coder container)",
    )?;
    ok(
        "the control: the program run by plain git in the coder container read the token, the App's key, MODEL_API_KEY, the bearer token and DATABASE_URL (the checks below can fail)",
    );

    if !ran_under(&sandboxed, "tini -- adam-git-sandbox") {
        bail!("the program did not run in the sandbox container (its marker does not say so)");
    }
    if sandboxed.contains("sleep infinity") {
        bail!("the program saw the coder container's first process");
    }
    secrets.none_in(
        &sandboxed,
        "the marker of the program that ran in the sandbox",
    )?;
    for name in [
        "MODEL_API_KEY",
        "A2A_BEARER_TOKENS",
        "DATABASE_URL",
        "GITHUB_APP",
    ] {
        if sandboxed.contains(name) {
            bail!("the marker of the program that ran in the sandbox names {name}");
        }
    }
    for path in ["serviceaccount/token", "github-app/private-key.pem"] {
        let (tried, failed) = attempts(&sandboxed, path);
        if tried == 0 || tried != failed {
            bail!("the program tried to read {path} {tried} times and was refused {failed} times");
        }
    }
    ok(
        "the program the configuration names (a filter.x.clean and a core.fsmonitor) ran in the sandbox container, as its tini's child, and its marker holds none of the secrets: the token and the key are 'No such file or directory', no variable of the coder's secrets, no process of the coder container",
    );
    Ok(())
}

/// Whether a marker says that the program ran as the pod's user in the container whose first process is this.
fn ran_under(marker: &str, first: &str) -> bool {
    let line = format!(
        r"(?m)^== ran as uid 10001, first process: .*{}",
        regex::escape(first)
    );
    Regex::new(&line).expect("escaped").is_match(marker)
}

/// How often the program tried to read a file, and how often there was none.
fn attempts(marker: &str, path: &str) -> (usize, usize) {
    let none = format!("{path}: No such file or directory");
    let count = |start: &str, end: &str| {
        marker
            .lines()
            .filter(|line| line.starts_with(start) && line.ends_with(end))
            .count()
    };
    (count("== file ", path), count("cat: ", &none))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str =
        "a: 1\ngit_sandbox:\n  root: /work\n  socket: \"/run/s/git.sock\"\nother:\n  socket: no\n";

    fn pod() -> Value {
        json!({
            "spec": {
                "automountServiceAccountToken": false,
                "volumes": [
                    {"name": "work", "persistentVolumeClaim": {"claimName": "w"}},
                    {"name": "git-sandbox", "emptyDir": {}},
                    {"name": "git-sandbox-tmp", "emptyDir": {}},
                    {"name": "kube-api-access", "projected": {}},
                    {"name": "github-app", "secret": {}},
                    {"name": "config", "configMap": {"name": "coder-config"}},
                ],
                "containers": [{"name": "coder", "volumeMounts": [
                    {"name": "work", "mountPath": "/work"},
                    {"name": "kube-api-access", "mountPath": TOKEN_DIR},
                    {"name": "github-app", "mountPath": "/var/run/secrets/github-app"},
                    {"name": "config", "mountPath": "/etc/adam/adam.yaml"},
                ]}],
                "initContainers": [{
                    "name": "git-sandbox", "restartPolicy": "Always",
                    "securityContext": {"readOnlyRootFilesystem": true},
                    "env": [{"name": "GIT_SANDBOX_LISTEN", "value": "/run/s/git.sock"}],
                    "volumeMounts": [
                        {"name": "work", "mountPath": "/work"},
                        {"name": "git-sandbox", "mountPath": "/run/s"},
                        {"name": "git-sandbox-tmp", "mountPath": "/tmp"},
                    ],
                }],
            },
            "status": {"initContainerStatuses": [{"name": "git-sandbox", "restartCount": 0, "ready": true}]},
        })
    }

    #[test]
    fn a_good_pod_has_no_fault_and_each_change_is_one() {
        assert_eq!(shape_faults(&pod(), CONFIG), Vec::<String>::new());
        let init = "/spec/initContainers/0";
        for (at, value) in [
            ("/spec/automountServiceAccountToken".into(), json!(true)),
            ("/spec/volumes/0/name".into(), json!("kube-api-access-x")),
            (
                "/spec/volumes/1".into(),
                json!({"name": "git-sandbox", "secret": {}}),
            ),
            ("/spec/volumes/5/configMap/name".into(), json!("other")),
            (
                "/spec/containers/0/volumeMounts/0/mountPath".into(),
                json!("/w"),
            ),
            (
                "/spec/containers/0/volumeMounts/1/mountPath".into(),
                json!("/t"),
            ),
            (
                "/spec/containers/0/volumeMounts/2/mountPath".into(),
                json!("/k"),
            ),
            (format!("{init}/restartPolicy"), json!("Never")),
            (
                format!("{init}/securityContext/readOnlyRootFilesystem"),
                json!(false),
            ),
            (
                format!("{init}/env/0"),
                json!({"name": "A", "valueFrom": {}}),
            ),
            (format!("{init}/env/0/value"), json!("/elsewhere")),
            (format!("{init}/volumeMounts/2/name"), json!("github-app")),
            (
                "/status/initContainerStatuses/0/restartCount".into(),
                json!(1),
            ),
            ("/status/initContainerStatuses/0/ready".into(), json!(false)),
        ] {
            let mut changed = pod();
            *changed.pointer_mut(&at).expect("the path is there") = value;
            assert!(!shape_faults(&changed, CONFIG).is_empty(), "{at}");
        }
        for flag in ["shareProcessNamespace", "hostPID", "hostIPC", "hostNetwork"] {
            let mut changed = pod();
            changed["spec"][flag] = json!(true);
            assert_eq!(shape_faults(&changed, CONFIG).len(), 1, "{flag}");
        }
        let mut changed = pod();
        changed["spec"]["initContainers"][0]["envFrom"] = json!([{"secretRef": {}}]);
        assert_eq!(shape_faults(&changed, CONFIG).len(), 1);
        assert!(!shape_faults(&Value::Null, "").is_empty());
    }

    #[test]
    fn the_socket_is_the_one_of_git_sandbox() {
        assert_eq!(file_socket(CONFIG).as_deref(), Some("/run/s/git.sock"));
        assert_eq!(file_socket("other:\n  socket: no\n"), None);
        assert_eq!(
            file_socket("git_sandbox:\n  root: /\nother:\n  socket: no\n"),
            None
        );
    }

    #[test]
    fn a_failure_names_the_secret_and_not_its_value() {
        let secrets = Secrets(vec![Secret {
            name: "model key",
            value: "hunter2".into(),
        }]);
        let found = secrets
            .none_in("x hunter2 y", "the log")
            .unwrap_err()
            .to_string();
        assert!(found.contains("model key") && !found.contains("hunter2"));
        assert!(secrets.none_in("x", "the log").is_ok());
        let lost = secrets.all_in("x", "the log").unwrap_err().to_string();
        assert!(lost.contains("model key") && !lost.contains("hunter2"));
    }

    #[test]
    fn a_marker_says_where_the_program_ran_and_what_it_was_refused() {
        let marker = "== ran as uid 10001, first process: /usr/bin/tini -- adam-git-sandbox \n== file /s/serviceaccount/token\ncat: /s/serviceaccount/token: No such file or directory\n";
        assert!(ran_under(marker, "tini -- adam-git-sandbox"));
        assert!(!ran_under(marker, "tini -- sleep infinity"));
        assert_eq!(attempts(marker, "serviceaccount/token"), (1, 1));
        assert_eq!(attempts(marker, "github-app/private-key.pem"), (0, 0));
    }

    #[test]
    fn the_coder_pod_sleeps_and_keeps_the_rest() {
        let set = |init: &str| {
            json!({"spec": {"template": {"metadata": {"labels": {"a": "b"}}, "spec": {
                "containers": [{"name": "coder", "image": "i", "args": ["x"], "livenessProbe": {}}],
                "initContainers": [{"name": init}],
            }}}})
        };
        let pod = sleeping_pod(&set("git-sandbox")).unwrap();
        let coder = &pod["spec"]["containers"][0];
        assert_eq!(coder["image"], "i");
        assert_eq!(coder["command"][2], "sleep");
        assert!(coder["args"].is_null() && coder["livenessProbe"].is_null());
        assert!(sleeping_pod(&set("other")).is_err());
    }
}
