//! kubectl against the cluster under test, and what more than one job makes in it.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::util::{Captured, Cmd, env_or};

/// The claim the run pods mount at /work.
pub const WORK_CLAIM: &str = "work-test";

pub fn say(what: impl AsRef<str>) {
    println!("== {}", what.as_ref());
}

pub fn ok(what: impl AsRef<str>) {
    println!("ok   {}", what.as_ref());
}

/// The end of a text, for a message.
pub fn tail(text: &str, chars: usize) -> String {
    let skip = text.chars().count().saturating_sub(chars);
    text.chars().skip(skip).collect::<String>().trim().into()
}

/// Asks every 3 s until it succeeds. The failure shows what the last attempt said.
pub fn until<T>(limit: u64, what: &str, mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let started = Instant::now();
    loop {
        match attempt() {
            Ok(value) => return Ok(value),
            Err(e) if started.elapsed() >= Duration::from_secs(limit) => bail!(
                "gave up after {limit}s waiting for: {what}. The last attempt said: {}",
                tail(&format!("{e:#}"), 700)
            ),
            Err(_) => std::thread::sleep(Duration::from_secs(3)),
        }
    }
}

/// kubectl in the namespace under test, as the cluster's admin or, with a kubeconfig, as someone else.
#[derive(Clone)]
pub struct Kube {
    pub namespace: String,
    config: Option<PathBuf>,
}

impl Kube {
    pub fn from_env() -> Self {
        Self {
            namespace: env_or("NAMESPACE", "coder-ns"),
            config: None,
        }
    }

    /// The namespace `default`, which holds the API server's Service.
    pub fn in_default() -> Self {
        Self {
            namespace: "default".into(),
            config: None,
        }
    }

    pub fn cmd(&self) -> Cmd {
        let cmd = Cmd::new("kubectl");
        match &self.config {
            Some(path) => cmd.arg("--kubeconfig").arg(path),
            None => cmd,
        }
        .args(["-n", &self.namespace])
    }

    /// Its standard output, trimmed. A failure shows the arguments and the standard error: neither may hold a secret, so
    /// a Secret goes through `apply`, whose text is on the standard input.
    pub fn run(&self, args: &[&str]) -> Result<String> {
        let out = self.cmd().args(args).capture()?;
        if !out.success() {
            bail!("kubectl {}: {}", args.join(" "), tail(&out.stderr, 700));
        }
        Ok(out.stdout.trim().into())
    }

    fn send(&self, args: &[&str], text: &str) -> Result<()> {
        let out = self
            .cmd()
            .args(args)
            .args(["-f", "-"])
            .stdin_text(text)
            .capture()?;
        if !out.success() {
            bail!("kubectl {}: {}", args.join(" "), tail(&out.stderr, 700));
        }
        Ok(())
    }

    pub fn apply(&self, text: &str) -> Result<()> {
        self.send(&["apply"], text)
    }

    pub fn apply_object(&self, object: &Value) -> Result<()> {
        self.apply(&object.to_string())
    }

    pub fn create(&self, text: &str) -> Result<()> {
        self.send(&["create"], text)
    }

    /// Asks the API server to admit an object, and makes nothing.
    pub fn dry_run(&self, text: &str) -> Result<()> {
        self.send(&["create", "--dry-run=server"], text)
    }

    /// Deletes pods and waits until they are gone. A pod that is not there is fine.
    pub fn delete_pods(&self, names: &[&str]) -> Result<()> {
        let mut args = vec!["delete", "pod", "--ignore-not-found", "--wait=true"];
        args.extend(names);
        self.run(&args).map(drop)
    }

    pub fn wait_ready(&self, pod: &str, secs: u64) -> Result<()> {
        let (pod, timeout) = (format!("pod/{pod}"), format!("--timeout={secs}s"));
        self.run(&["wait", &pod, "--for=condition=Ready", &timeout])
            .map(drop)
            .with_context(|| format!("{pod} did not become ready"))
    }

    /// A command in a container. The caller reads the exit code.
    pub fn exec(&self, pod: &str, container: &str, args: &[&str]) -> Result<Captured> {
        self.cmd()
            .args(["exec", pod, "-c", container, "--"])
            .args(args)
            .capture()
    }

    /// Fails on a cluster older than the chart's floor (ADR 0080).
    pub fn check_version(&self) -> Result<()> {
        let version: Value = serde_json::from_str(&self.run(&["version", "-o", "json"])?)?;
        let minor = version["serverVersion"]["minor"].as_str().unwrap_or("");
        let minor: u32 = minor
            .trim_end_matches('+')
            .parse()
            .context("read the cluster's version")?;
        say(format!("the cluster is Kubernetes 1.{minor}"));
        if minor < 37 {
            bail!("the chart's floor is Kubernetes 1.37 (ADR 0080)");
        }
        Ok(())
    }

    /// Makes the namespace and claims of 1 GiB.
    pub fn make_claims(&self, claims: &[&str]) -> Result<()> {
        self.apply_object(&json!({
            "apiVersion": "v1", "kind": "Namespace", "metadata": {"name": self.namespace}
        }))?;
        claims.iter().try_for_each(|name| {
            self.apply_object(&json!({
                "apiVersion": "v1", "kind": "PersistentVolumeClaim", "metadata": {"name": name},
                "spec": {"accessModes": ["ReadWriteOnce"], "resources": {"requests": {"storage": "1Gi"}}}
            }))
        })
    }

    pub fn apply_secret(&self, name: &str, pairs: Value) -> Result<()> {
        self.apply_object(&json!({
            "apiVersion": "v1", "kind": "Secret", "metadata": {"name": name}, "type": "Opaque", "stringData": pairs
        }))
    }

    /// Waits until the API server has type-checked the admission policies. A CEL expression it could not type-check is a
    /// warning on the policy, and a mistake of the chart.
    pub fn check_admission_policies(&self) -> Result<()> {
        let path = "jsonpath={.items[*].status.typeChecking.expressionWarnings}";
        until(
            30,
            "the admission policy to have no type-checking warning",
            || {
                let warnings = self.run(&["get", "validatingadmissionpolicy", "-o", path])?;
                if !warnings.is_empty() {
                    bail!("the policy has type-checking warnings: {warnings}");
                }
                Ok(())
            },
        )
    }

    /// Waits until the quota counts no pod: a pod counts until it is gone, and the count moves a moment later.
    pub fn wait_for_quota(&self) -> Result<()> {
        until(
            180,
            "the quota coder-run-pods to count no earlier pod",
            || {
                let used = self.run(&[
                    "get",
                    "resourcequota",
                    "coder-run-pods",
                    "-o",
                    "jsonpath={.status.used.pods}",
                ])?;
                if used != "0" {
                    bail!("it counts {used}");
                }
                Ok(())
            },
        )
    }

    /// The template of a run pod, as the chart wrote it.
    pub fn pod_template(&self) -> Result<String> {
        let path = r"jsonpath={.data.pod\.yaml}";
        let text = self.run(&["get", "configmap", "coder-run-pod", "-o", path])?;
        Ok(format!("{text}\n"))
    }

    /// kubectl as the coder's ServiceAccount, which the admission policy is matched to. Its kubeconfig, readable by its
    /// owner alone, is a file of `dir`.
    pub fn as_coder(&self, dir: &Path) -> Result<Self> {
        let token = self.run(&["create", "token", "coder", "--duration=1h"])?;
        let view = ["config", "view", "--raw", "--minify", "-o"];
        let of_cluster = |field: &str| {
            let path = format!("jsonpath={{.clusters[0].cluster.{field}}}");
            self.run(&[&view[..], &[path.as_str()]].concat())
        };
        let config = json!({
            "apiVersion": "v1", "kind": "Config", "current-context": "test",
            "clusters": [{"name": "test", "cluster": {
                "server": of_cluster("server")?,
                "certificate-authority-data": of_cluster("certificate-authority-data")?,
            }}],
            "users": [{"name": "coder", "user": {"token": token}}],
            "contexts": [{"name": "test", "context": {
                "cluster": "test", "user": "coder", "namespace": self.namespace,
            }}],
        });
        let path = dir.join("kubeconfig");
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut f| f.write_all(config.to_string().as_bytes()))
            .context("write the coder's kubeconfig")?;
        Ok(Self {
            namespace: self.namespace.clone(),
            config: Some(path),
        })
    }

    /// The kubeconfig of `as_coder`.
    pub fn config(&self) -> &Path {
        self.config.as_deref().unwrap_or(Path::new(""))
    }

    /// Prints what kubectl says, whether it fails or not.
    fn show(&self, lines: usize, args: &[&str]) {
        if let Ok(out) = self.cmd().args(args).capture() {
            let text = out.combined();
            let all: Vec<&str> = text.lines().collect();
            for line in &all[all.len().saturating_sub(lines)..] {
                eprintln!("{line}");
            }
        }
    }

    /// The pods and the events: what every failure shows. Never a Secret and never a token.
    pub fn show_pods(&self) {
        self.show(200, &["get", "pods", "-o", "wide"]);
        self.show(30, &["get", "events", "--sort-by=.lastTimestamp"]);
    }

    /// `show_pods`, with the policies, the logs of the proxy and the sandbox (one line per decision or command, never an
    /// argument, a query or a header) and the network plugin's.
    pub fn show_all(&self) {
        say("what the cluster says");
        let proxy = "app.kubernetes.io/component=egress-proxy";
        let what = "services,endpoints,networkpolicy,resourcequota";
        self.show_pods();
        self.show(200, &["get", what, "-o", "wide"]);
        self.show(120, &["describe", "pods"]);
        self.show(200, &["describe", "networkpolicy"]);
        self.show(
            60,
            &[
                "logs",
                "-l",
                proxy,
                "--all-containers",
                "--prefix",
                "--tail=60",
            ],
        );
        self.show(
            40,
            &["logs", "sandbox-check", "-c", "git-sandbox", "--tail=40"],
        );
        let system = Self {
            namespace: "kube-system".into(),
            config: None,
        };
        system.show(60, &["get", "pods", "-o", "wide"]);
        system.show(30, &["logs", "-l", "app=kindnet", "--tail=30"]);
        self.show(40, &["get", "validatingadmissionpolicy", "-o", "yaml"]);
    }
}

/// The image `run-pods` builds and loads.
pub fn image() -> String {
    format!(
        "{}:{}",
        env_or("IMAGE", "adam-run-test"),
        env_or("TAG", "ci")
    )
}

/// Fails when `run-pods` has not built the image.
pub fn require_image(image: &str) -> Result<()> {
    let found = Cmd::new("docker")
        .args(["image", "inspect", image])
        .capture()?;
    if !found.success() {
        bail!(
            "the image {image} is not built: run `cargo xtask cluster run-pods` first (it builds and loads it)"
        );
    }
    Ok(())
}

/// A pod no policy of the chart selects, as the run pods' user, with no token.
pub fn plain_pod(name: &str, container: &str, image: &str, command: &[&str]) -> Value {
    json!({
        "apiVersion": "v1", "kind": "Pod", "metadata": {"name": name},
        "spec": {
            "terminationGracePeriodSeconds": 1,
            "automountServiceAccountToken": false,
            "securityContext": {"runAsUser": 10001, "runAsGroup": 10001, "runAsNonRoot": true, "fsGroup": 10001},
            "containers": [{
                "name": container, "image": image, "imagePullPolicy": "IfNotPresent", "command": command,
            }],
        },
    })
}

/// `plain_pod` with a claim mounted.
pub fn with_claim(mut pod: Value, claim: &str, at: &str) -> Value {
    pod["spec"]["volumes"] =
        json!([{"name": "data", "persistentVolumeClaim": {"claimName": claim}}]);
    pod["spec"]["containers"][0]["volumeMounts"] = json!([{"name": "data", "mountPath": at}]);
    pod
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_asks_again_until_it_gets_an_answer_or_gives_up() {
        let mut asked = 0;
        let answer = until(60, "x", || {
            asked += 1;
            if asked < 2 {
                bail!("not yet")
            }
            Ok(asked)
        });
        assert_eq!(answer.unwrap(), 2);
        let gave_up = until(0, "the pod", || -> Result<()> { bail!("still starting") });
        let said = gave_up.unwrap_err().to_string();
        assert!(said.contains("the pod") && said.contains("still starting"));
    }

    #[test]
    fn the_tail_is_cut_at_a_character() {
        assert_eq!(tail("aéb", 2), "éb");
        assert_eq!(tail("ab\n", 9), "ab");
    }
}
