//! The git sandbox (ADR 0041), the pod around it, and the CPU guard.

use super::*;

/// Where the in-cluster client of Kubernetes reads its token.
const TOKEN_DIR: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
/// The one rule the CPU guard adds to the Role: read only.
const METRICS_RULE: &str = r#"  - apiGroups: ["metrics.k8s.io"]
    resources: ["pods"]
    verbs: ["get", "list"]
"#;

fn same_work_path(r: &Render) -> bool {
    r.sandbox().mount_path("work") == "/work" && r.coder().mount_path("work") == "/work"
}

/// Whether the socket is in a directory both containers mount, and both are told where it is.
fn same_socket(r: &Render) -> bool {
    let socket = r.sandbox().env_value("GIT_SANDBOX_LISTEN");
    let Some((dir, _)) = socket.rsplit_once('/') else {
        return false;
    };
    socket == r.coder().env_value("GIT_SANDBOX_SOCKET")
        && r.sandbox().mount_path("git-sandbox") == dir
        && r.coder().mount_path("git-sandbox") == dir
}

fn same_image(r: &Render) -> bool {
    let sandbox = r.sandbox();
    let coder = r.coder();
    let image = sandbox.grep("^          image: ");
    !image.is_empty() && image == coder.grep("^          image: ")
}

pub fn run(t: &mut Sheet) {
    // The git sandbox (ADR 0041, open decision 6; issue #118): the container of the coder pod in which the coder's local git
    // runs, because git runs what a repository's configuration names and a run controls some repositories. What makes it a
    // sandbox is what it does not have, so these checks are about absence: no Secret, no variable of a secret, no service-account
    // token, none of the coder's other volumes, no view of the coder's processes. They are the render's half of the proof;
    // `cargo xtask cluster run-pods` shows the same things on a cluster.

    let r = t.render(with_run_pods());
    t.check(
        "git sandbox: one init container named git-sandbox",
        r.sidecar_names()
            .iter()
            .filter(|n| *n == "git-sandbox")
            .count()
            == 1,
    );
    t.check("git sandbox: a native sidecar (restartPolicy Always): it starts before the coder and stops after it", r.sandbox().has("^          restartPolicy: Always$"));
    t.check(
        "git sandbox: it is the first init container, so it starts first",
        r.sidecar_names()
            .first()
            .is_some_and(|n| n == "git-sandbox"),
    );
    t.check(
        "git sandbox: the coder's own image (adam-git-sandbox and adam-git are in it)",
        same_image(&r),
    );
    t.check(
        "git sandbox: tini, then the server",
        r.sandbox()
            .has(r#"^          command: \["tini", "--", "adam-git-sandbox"\]$"#),
    );
    t.check(
        "git sandbox: it listens on a socket and its root is the work volume",
        r.sandbox().names_under("env")
            == [
                "GIT_SANDBOX_LISTEN",
                "GIT_SANDBOX_ROOT",
                "GIT_SANDBOX_MAX_COMMANDS",
            ],
    );
    t.check(
        "git sandbox: ... GIT_SANDBOX_ROOT is /work",
        r.sandbox().env_value("GIT_SANDBOX_ROOT") == "/work",
    );
    t.check(
        "git sandbox: ... GIT_SANDBOX_MAX_COMMANDS is 64",
        r.sandbox().env_value("GIT_SANDBOX_MAX_COMMANDS") == "64",
    );
    t.check(
        "git sandbox: ... every variable is a literal: no valueFrom, no secretKeyRef, no fieldRef",
        r.sandbox()
            .lacks("valueFrom|secretKeyRef|configMapKeyRef|fieldRef|resourceFieldRef"),
    );
    t.check("git sandbox: no envFrom", r.sandbox().lacks("envFrom"));
    t.check(
        "git sandbox: no Secret volume or secret name",
        r.sandbox().lacks("secretName|secret:|defaultMode"),
    );
    t.check("git sandbox: none of the secrets' names appears in it", r.sandbox().lacks("MODEL_API_KEY|GITHUB_TOKEN|GITHUB_APP|DATABASE_URL|A2A_BEARER|SEARCH_MCP_TOKEN|CONTEXT7|PRIVATE KEY|private-key|github-app|card-signing"));
    t.check("git sandbox: it mounts the work volume, its socket directory and its own /tmp, and nothing else", r.sandbox().names_under("volumeMounts") == ["work", "git-sandbox", "git-sandbox-tmp"]);
    t.check(
        "git sandbox: no token mount, no service-account directory",
        r.sandbox()
            .lacks("kube-api-access|serviceaccount|run-pod|extra-mcp"),
    );
    t.check("git sandbox: the work volume is at the same path as in the coder (the commands carry paths)", same_work_path(&r));
    t.check("git sandbox: the socket is in a directory both containers mount, and the coder is told where", same_socket(&r));
    t.check(
        "git sandbox: the work volume is mounted read-write, whole (no subPath, no readOnly)",
        r.sandbox()
            .after("^            - name: work$", 2)
            .lacks("subPath|readOnly"),
    );
    t.check(
        "git sandbox: a read-only root file system",
        r.sandbox()
            .has("^            readOnlyRootFilesystem: true$"),
    );
    t.check(
        "git sandbox: no privilege escalation",
        r.sandbox()
            .has("^            allowPrivilegeEscalation: false$"),
    );
    t.check(
        "git sandbox: every capability dropped",
        r.sandbox().has(r#"^              drop: \["ALL"\]$"#),
    );
    t.check(
        "git sandbox: the default seccomp profile",
        r.sandbox().has("^              type: RuntimeDefault$"),
    );
    t.check("git sandbox: not privileged, no uid of its own (the pod's applies to both containers: the same user)", r.sandbox().lacks("privileged|runAsUser|runAsGroup|runAsNonRoot|procMount|hostPID|hostNetwork"));
    t.check(
        "git sandbox: the pod runs as 10001:10001, non-root, for every container",
        r.sts().has("^        runAsUser: 10001$"),
    );
    t.check(
        "git sandbox: ... group 10001 and fsGroup 10001",
        r.sts().has("^        runAsGroup: 10001$"),
    );
    t.check(
        "git sandbox: ... runAsNonRoot",
        r.sts().has("^        runAsNonRoot: true$"),
    );
    t.check(
        "git sandbox: the coder container sets no uid of its own either",
        r.coder().lacks("runAsUser|runAsGroup"),
    );
    t.check(
        "git sandbox: a memory limit (a program a filter starts is stopped by it)",
        r.sandbox().has("^              memory: 1Gi$"),
    );
    t.check(
        "git sandbox: ... and a request",
        r.sandbox().has("^              cpu: 100m$"),
    );
    t.check("git sandbox: started only after the server answers: a startup probe that runs git --version through the relay", r.sandbox().has("adam-git --version"));
    t.check(
        "git sandbox: ... restarted when it stops answering: a liveness probe",
        r.sandbox().has("^          livenessProbe:$"),
    );
    t.check(
        "git sandbox: ... the probes run in the root (a directory the server accepts)",
        r.sandbox().has(
            "cd /work && exec env GIT_SANDBOX_SOCKET=/run/git-sandbox/git.sock adam-git --version",
        ),
    );

    // The pod: no shared process namespace, and the token for the coder container alone.
    t.check("pod: no shareProcessNamespace (the sandbox has a PID namespace of its own: the coder's processes are not in its /proc)", r.sts().lacks("shareProcessNamespace"));
    t.check(
        "pod: ... no hostPID, hostIPC or hostNetwork either",
        r.sts().lacks("hostPID|hostIPC|hostNetwork"),
    );
    t.check(
        "pod: ... and the run pod template shares none either",
        r.run_pod().lacks("shareProcessNamespace|hostPID"),
    );
    t.check(
        "pod: automountServiceAccountToken is false (no container gets the token by default)",
        r.sts().has("^      automountServiceAccountToken: false$"),
    );
    t.check(
        "pod: ... and not true anywhere in it",
        r.sts().lacks("automountServiceAccountToken: true"),
    );
    t.check(
        "pod: the token is a projected volume, kube-api-access",
        r.volume("kube-api-access").has("^          projected:$"),
    );
    t.check(
        "pod: ... of a service-account token that expires",
        r.volume("kube-api-access")
            .has("^                  expirationSeconds: 3607$"),
    );
    t.check(
        "pod: ... with the cluster's CA",
        r.volume("kube-api-access")
            .has("^                  name: kube-root-ca.crt$"),
    );
    t.check(
        "pod: ... and the namespace, from the downward API",
        r.volume("kube-api-access")
            .has("fieldPath: metadata.namespace"),
    );
    t.check(
        "pod: ... mounted at the path the in-cluster client reads, once, in the whole pod",
        r.sts().count(&format!("mountPath: {TOKEN_DIR}$")) == 1,
    );
    t.check(
        "pod: ... and that mount is the coder container's",
        r.coder()
            .has("^              mountPath: /var/run/secrets/kubernetes.io/serviceaccount$"),
    );
    t.check(
        "pod: ... read-only",
        r.coder()
            .after(&format!("mountPath: {TOKEN_DIR}$"), 1)
            .has("readOnly: true"),
    );
    t.check("pod: ... in the coder container alone: not in the git sandbox, not in the GitHub MCP server", r.sidecars().lacks("kube-api-access|serviceaccount"));
    t.check(
        "pod: the coder container mounts the token, the socket directory and the work volume",
        ["kube-api-access", "git-sandbox", "work"]
            .iter()
            .all(|v| r.coder().names_under("volumeMounts").contains(v)),
    );
    t.check(
        "pod: the socket directory is an emptyDir",
        r.volume("git-sandbox").has(r"^          emptyDir: \{\}$"),
    );
    t.check(
        "pod: the sandbox's /tmp is an emptyDir in memory, with a size limit",
        r.volume("git-sandbox-tmp")
            .has("^            medium: Memory$"),
    );
    t.check(
        "pod: ... of 64Mi",
        r.volume("git-sandbox-tmp")
            .has(r#"^            sizeLimit: "64Mi"$"#),
    );
    t.check("pod: the coder has GIT_SANDBOX_SOCKET (its git commands that carry no credential go to the sandbox), once", r.count("name: GIT_SANDBOX_SOCKET$") == 1);
    t.check(
        "pod: ... in the coder container",
        r.coder().has("^            - name: GIT_SANDBOX_SOCKET$"),
    );
    t.check(
        "pod: ... and the other containers have none of the sandbox's variables",
        r.sidecar("github-mcp").has("command:")
            && r.sidecar("github-mcp").lacks("GIT_SANDBOX|git-sandbox"),
    );
    t.check(
        "pod: the run pod template mentions no git sandbox (it is the coder pod's)",
        r.run_pod().lacks("git-sandbox|GIT_SANDBOX|adam-git"),
    );
    t.check(
        "pod: the admission policy is for the run pods only and says nothing of the sandbox",
        r.policy().lacks("git-sandbox|GIT_SANDBOX"),
    );
    t.check(
        "pod: the GitHub MCP server is still there, second, a native sidecar with no token either",
        r.sidecar_names() == ["git-sandbox", "github-mcp"],
    );
    let r = t.render(with_run_pods().set("githubMcp.enabled=false"));
    t.check(
        "githubMcp off: the git sandbox is the only init container",
        r.sidecar_names().len() == 1,
    );
    t.check(
        "githubMcp off: ... and still first and a sidecar",
        r.sandbox().has("^          restartPolicy: Always$"),
    );
    let r = t.render(
        with_run_pods()
            .set("podSecurityContext.runAsUser=20000")
            .set("podSecurityContext.runAsGroup=20000")
            .set("podSecurityContext.fsGroup=20000"),
    );
    t.check("a deployment's own user: one pod-level setting moves both containers (the sandbox has none of its own)", r.sts().has("^        runAsUser: 20000$"));
    t.check(
        "... and the sandbox still sets no user",
        r.sandbox().lacks("runAsUser|runAsGroup"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.gitSandbox.resources.limits.memory=2Gi")
            .set("runPods.gitSandbox.resources.requests.memory=256Mi")
            .set("runPods.gitSandbox.tmpSize=128Mi")
            .set("runPods.gitSandbox.maxCommands=16"),
    );
    t.check(
        "values: the sandbox's memory limit",
        r.sandbox().has("^              memory: 2Gi$"),
    );
    t.check(
        "values: ... its request",
        r.sandbox().has("^              memory: 256Mi$"),
    );
    t.check(
        "values: ... its /tmp",
        r.volume("git-sandbox-tmp")
            .has(r#"^            sizeLimit: "128Mi"$"#),
    );
    t.check(
        "values: ... its concurrency",
        r.sandbox().env_value("GIT_SANDBOX_MAX_COMMANDS") == "16",
    );
    let r = t.render(with_run_pods().set("runPods.gitSandbox.maxCommands=4096"));
    t.check(
        "values: maxCommands 4096 is the top",
        r.sandbox().env_value("GIT_SANDBOX_MAX_COMMANDS") == "4096",
    );
    // The other places the pod gets volumes and secrets: the sandbox gets none of them.
    let r = t.render(
        with_run_pods()
            .set("mcp.context7.enabled=true")
            .set("a2a.cardSigning.secretName=sign")
            .set("github.auth=app")
            .set("github.app.id=1")
            .set("github.app.owners={acme}")
            .set("github.app.privateKeySecret=k"),
    );
    t.check("with an extra MCP server, a card-signing key and an App key mounted in the coder: the sandbox holds none of them", r.sandbox().names_under("volumeMounts") == ["work", "git-sandbox", "git-sandbox-tmp"]);
    t.check(
        "... they are the coder's",
        r.coder().names_under("volumeMounts")
            == [
                "work",
                "config",
                "github-app",
                "extra-mcp",
                "run-pod",
                "kube-api-access",
                "git-sandbox",
                "card-signing",
            ],
    );
    t.check(
        "... and the sandbox has no variable from a Secret",
        r.sandbox().lacks("secretKeyRef|secretName|envFrom"),
    );
    // The roles and topologies.
    let r = t.render(with_run_pods().set("config.role=control-plane"));
    t.check(
        "control plane: no git sandbox, no socket, no projected token (it starts no commands)",
        r.lacks("git-sandbox|GIT_SANDBOX|kube-api-access"),
    );
    let r = t.render(with_run_pods().set("topology=split"));
    t.check(
        "split: the worker has the sandbox",
        r.sandbox().has("^          restartPolicy: Always$"),
    );
    t.check(
        "split: ... and the coder's socket",
        r.coder().has("^            - name: GIT_SANDBOX_SOCKET$"),
    );
    t.check(
        "split: ... the front has none of it",
        r.doc("Deployment")
            .lacks("git-sandbox|GIT_SANDBOX|kube-api-access|initContainers"),
    );
    let r = t.render(
        with_run_pods()
            .set("workspace.placement=shared")
            .set("workspace.sharedVolume.existingClaim=mine")
            .set("replicaCount=2"),
    );
    t.check(
        "shared volume: every worker pod has the sandbox, on the same claim as the coder",
        r.volume("work").has("^            claimName: mine$"),
    );
    t.check(
        "shared volume: ... mounted at the same path in both",
        same_work_path(&r),
    );
    let r = t.render(with_run_pods());
    t.check(
        "default volume: the sandbox mounts the volume the claim template makes (work)",
        r.sts().has("^        name: work$"),
    );
    // The CPU guard (draft): off, nothing of it; on, the settings and one read-only rule.
    t.check(
        "cpu guard off: no RUN_POD_CPU_GUARD setting and no metrics.k8s.io rule",
        r.lacks(r"RUN_POD_CPU_GUARD|metrics\.k8s\.io"),
    );
    let r = t.render(with_run_pods().set("runPods.cpuGuard.enabled=true"));
    t.check(
        "cpu guard on: the guard is a setting",
        r.sts().has("name: RUN_POD_CPU_GUARD$"),
    );
    t.check(
        "cpu guard on: the action defaults to stop",
        r.sts().env_value("RUN_POD_CPU_GUARD_ACTION") == "stop",
    );
    t.check(
        "cpu guard on: the numbers are the design's",
        [
            ("RUN_POD_CPU_GUARD_HIGH_FRACTION", "0.8"),
            ("RUN_POD_CPU_GUARD_QUIET_SECS", "300"),
            ("RUN_POD_CPU_GUARD_SUSTAINED_SECS", "600"),
            ("RUN_POD_CPU_GUARD_SAMPLE_SECS", "30"),
            ("RUN_POD_CPU_GUARD_WARMUP_SECS", "120"),
            ("RUN_POD_CPU_GUARD_WARN_SECS", "0"),
        ]
        .iter()
        .all(|(name, value)| r.sts().env_is(name, value)),
    );
    t.check(
        "cpu guard on: the Role may get and list pods of metrics.k8s.io",
        r.named("Role", "coder-run-pods")
            .has(r#"apiGroups: \["metrics.k8s.io"\]"#),
    );
    t.check(
        "cpu guard on: ... read only, and nothing else new",
        r.named("Role", "coder-run-pods")
            .after(r#"apiGroups: \["metrics.k8s.io"\]"#, 2)
            .as_str()
            == METRICS_RULE,
    );
    t.check(
        "cpu guard on: ... the pods rule of the coder is unchanged",
        r.named("Role", "coder-run-pods")
            .has(r#"verbs: \["create", "delete", "get", "list", "watch"\]"#),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.action=flag")
            .set("runPods.cpuGuard.highFraction=0.9")
            .set("runPods.cpuGuard.warnSecs=3600"),
    );
    t.check(
        "cpu guard: the values reach the coder",
        [
            ("RUN_POD_CPU_GUARD_ACTION", "flag"),
            ("RUN_POD_CPU_GUARD_HIGH_FRACTION", "0.9"),
            ("RUN_POD_CPU_GUARD_WARN_SECS", "3600"),
        ]
        .iter()
        .all(|(name, value)| r.sts().env_is(name, value)),
    );
    t.refused(
        "cpu guard refused: an action that is not flag or stop",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.action=kill"),
    );
    t.refused(
        "cpu guard refused: a source that is not metrics-api",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.source=cgroup"),
    );
    t.refused(
        "cpu guard refused: a sample under 10 s",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.sampleSecs=9"),
    );
    t.refused(
        "cpu guard refused: a fraction under 0.5",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.highFraction=0.4"),
    );
    t.refused(
        "cpu guard refused: a fraction over 1",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.highFraction=1.5"),
    );
    t.refused(
        "cpu guard refused: a sustained time under twice the sample",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.sampleSecs=100")
            .set("runPods.cpuGuard.sustainedSecs=150"),
    );
    t.refused(
        "cpu guard refused: warnSecs under 600 and not 0",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.warnSecs=100"),
    );
    t.refused(
        "cpu guard refused: stop with a quiet time over the sustained time",
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.quietSecs=900"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.cpuGuard.enabled=true")
            .set("runPods.cpuGuard.action=flag")
            .set("runPods.cpuGuard.quietSecs=900"),
    );
    t.check(
        "cpu guard: flag is not held to quiet <= sustained",
        r.sts().has("name: RUN_POD_CPU_GUARD$"),
    );
    // Refusals.
    t.refused(
        "refused: a waitSecs below idleSecs + 62 (the idle life, the sweep and the delete grace)",
        with_run_pods()
            .set("runPods.idleSecs=900")
            .set("runPods.waitSecs=961"),
    );
    let e = t.error(
        with_run_pods()
            .set("runPods.idleSecs=900")
            .set("runPods.waitSecs=961"),
    );
    t.check(
        "... the error names the bound",
        e.has(r"must be at least runPods.idleSecs \+ 62"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.idleSecs=900")
            .set("runPods.waitSecs=962"),
    );
    t.check(
        "waitSecs of exactly idleSecs + 62 is accepted",
        r.sts().has("name: RUN_POD_WAIT_SECS"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.idleSecs=0")
            .set("runPods.waitSecs=0"),
    );
    t.check(
        "idleSecs 0 (keep the pod until the run ends) puts no bound on the wait",
        r.sts().has("name: RUN_POD_IDLE_SECS"),
    );
    t.refused(
        "refused: the sandbox without a memory limit",
        with_run_pods().set("runPods.gitSandbox.resources.limits.memory=null"),
    );
    t.refused(
        "refused: a /tmp size that is not a quantity",
        with_run_pods().set("runPods.gitSandbox.tmpSize=lots"),
    );
    t.refused(
        "refused: no commands at once",
        with_run_pods().set("runPods.gitSandbox.maxCommands=0"),
    );
    t.refused(
        "refused: more commands than the server takes",
        with_run_pods().set("runPods.gitSandbox.maxCommands=4097"),
    );
    t.refused(
        "refused: maxCommands that is not a number",
        with_run_pods().string("runPods.gitSandbox.maxCommands=many"),
    );
    t.refused(
        "refused: runPods.gitSandbox that is not a map",
        with_run_pods().set("runPods.gitSandbox.resources=null"),
    );
    let e = t.error(with_run_pods().string("config.extraEnv.GIT_SANDBOX_SOCKET=/tmp/x.sock"));
    t.refused(
        "refused: GIT_SANDBOX_SOCKET in extraEnv with run pods on (the chart sets it)",
        with_run_pods().string("config.extraEnv.GIT_SANDBOX_SOCKET=/tmp/x.sock"),
    );
    t.check(
        "... the error names it",
        e.has("config.extraEnv sets GIT_SANDBOX_SOCKET"),
    );
    t.renders(
        "with run pods off, extraEnv may name a sandbox of the deployment's own",
        plain().string("config.extraEnv.GIT_SANDBOX_SOCKET=/tmp/x.sock"),
    );
}
