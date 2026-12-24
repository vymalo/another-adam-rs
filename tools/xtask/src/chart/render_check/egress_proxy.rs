//! The egress proxy of the run pods and its allow-list (ADR 0042).

use super::*;

/// The entries that are no plain host name.
fn odd_entries(r: &Render) -> Vec<String> {
    let list = r.allow_list();
    let plain = list.grep("^[a-z0-9][a-z0-9.-]*[a-z0-9]$");
    list.as_str()
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !plain.contains(l))
        .map(str::to_string)
        .collect()
}

pub fn run(t: &mut Sheet) {
    // The egress proxy itself (ADR 0042): a Deployment of the coder's image, a Service, its allow-list.
    let r = t.render(with_run_pods());
    t.check(
        "proxy: the Deployment runs adam-egress from the coder's own image",
        r.doc("Deployment")
            .has(r#"command: \["tini", "--", "adam-egress"\]"#),
    );
    t.check(
        "proxy: ... image.repository:image.tag, no other image",
        r.doc("Deployment")
            .has(r#"image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234""#),
    );
    t.check(
        "proxy: two replicas by default",
        r.doc("Deployment").has("^  replicas: 2$"),
    );
    t.check(
        "proxy: a rolling update that never takes the last pod away",
        r.doc("Deployment").has("^      maxUnavailable: 0$"),
    );
    t.check(
        "proxy: non-root, uid 10001",
        r.doc("Deployment").has("runAsUser: 10001"),
    );
    t.check(
        "proxy: ... runAsNonRoot",
        r.doc("Deployment").has("runAsNonRoot: true"),
    );
    t.check(
        "proxy: ... a read-only root file system",
        r.doc("Deployment").has("readOnlyRootFilesystem: true"),
    );
    t.check(
        "proxy: ... no privilege escalation",
        r.doc("Deployment").has("allowPrivilegeEscalation: false"),
    );
    t.check(
        "proxy: ... every capability dropped",
        r.doc("Deployment").has(r#"drop: \["ALL"\]"#),
    );
    t.check(
        "proxy: ... the runtime's default seccomp profile",
        r.doc("Deployment").has("type: RuntimeDefault"),
    );
    t.check(
        "proxy: ... no service account token",
        r.doc("Deployment")
            .has("automountServiceAccountToken: false"),
    );
    t.check(
        "proxy: ... its own ServiceAccount, with no token either",
        r.named("ServiceAccount", "coder-egress")
            .has("automountServiceAccountToken: false"),
    );
    t.check(
        "proxy: no host network, PID or IPC, no privileged container, no hostPath",
        r.doc("Deployment")
            .lacks("hostNetwork|hostPID|hostIPC|privileged: true|hostPath"),
    );
    t.check(
        "proxy: the allow-list is a file ...",
        r.doc("Deployment").has("name: EGRESS_ALLOW_FILE"),
    );
    t.check(
        "proxy: ... mounted at /etc/adam-egress ...",
        r.doc("Deployment").has("mountPath: /etc/adam-egress"),
    );
    t.check(
        "proxy: ... read-only ...",
        r.doc("Deployment").has("^              readOnly: true$"),
    );
    t.check(
        "proxy: ... from the chart's ConfigMap",
        r.doc("Deployment").has("name: coder-egress-allow"),
    );
    t.check(
        "proxy: a changed list is a deploy (checksum annotation)",
        r.doc("Deployment")
            .has("checksum/egress-allow: [0-9a-f]{64}"),
    );
    t.check(
        "proxy: EGRESS_PORTS is 443",
        r.doc("Deployment").has(r#"value: "443""#),
    );
    t.check(
        "proxy: the private ranges are refused by the proxy itself (EGRESS_DENY_CIDRS)",
        r.doc("Deployment").has(
            r#"value: "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,100.64.0.0/10""#,
        ),
    );
    t.check(
        "proxy: readiness and liveness on /healthz",
        r.doc("Deployment").count("path: /healthz") == 2,
    );
    t.check(
        "proxy: ... a readiness probe ...",
        r.doc("Deployment").has("^          readinessProbe:$"),
    );
    t.check(
        "proxy: ... and a liveness probe",
        r.doc("Deployment").has("^          livenessProbe:$"),
    );
    t.check(
        "proxy: it listens on 3128",
        r.doc("Deployment").has("containerPort: 3128"),
    );
    t.check(
        "proxy: the memory limit is a value",
        r.doc("Deployment").has("^              memory: 256Mi$"),
    );
    t.check(
        "proxy: the Service is ClusterIP on 3128 ...",
        r.named("Service", "coder-egress").has("^      port: 3128$"),
    );
    t.check(
        "proxy: ... selecting the proxy's pods",
        r.named("Service", "coder-egress")
            .has("^    app.kubernetes.io/component: egress-proxy$"),
    );
    t.check(
        "proxy: the PodDisruptionBudget keeps one pod",
        r.named("PodDisruptionBudget", "coder-egress")
            .has("minAvailable: 1"),
    );
    let r = t.render(with_run_pods().set("runPods.egressProxy.replicas=1"));
    t.check(
        "proxy: replicas is a value",
        r.doc("Deployment").has("^  replicas: 1$"),
    );
    t.check(
        "proxy: one replica: no PodDisruptionBudget (it would block every drain)",
        r.lacks("^kind: PodDisruptionBudget$"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.egressProxy.resources.limits.memory=512Mi")
            .set("runPods.egressProxy.nodeSelector.pool=infra")
            .set("runPods.egressProxy.tolerations[0].key=infra"),
    );
    t.check(
        "proxy: values drive the memory limit ...",
        r.doc("Deployment").has("^              memory: 512Mi$"),
    );
    t.check(
        "proxy: ... the node selector ...",
        r.doc("Deployment").has("pool: infra"),
    );
    t.check(
        "proxy: ... and the tolerations",
        r.doc("Deployment").has("key: infra"),
    );

    // The allow-list (ADR 0042): the default hosts, once each, lower case, and nothing broad.
    let r = t.render(with_run_pods());
    for host in [
        "registry.npmjs.org",
        "pypi.org",
        "files.pythonhosted.org",
        "crates.io",
        "static.crates.io",
        "index.crates.io",
        "proxy.golang.org",
        "sum.golang.org",
        "github.com",
        "codeload.github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
        "pub.dev",
    ] {
        t.check(
            &format!("allow-list: {host} by default"),
            r.allow_list().line(host),
        );
    }
    t.check(
        "allow-list: only plain host names by default (no wildcard, no suffix, no scheme)",
        odd_entries(&r).is_empty(),
    );
    t.check("allow-list: storage.googleapis.com is not on it (it serves every bucket of Google Cloud Storage)", !r.allow_list().line("storage.googleapis.com"));
    let r = t.render(with_run_pods().set(
        "runPods.egressProxy.extraAllow={Models.Example.com,.internal.example.org,github.com}",
    ));
    t.check(
        "allow-list: extraAllow is added, in lower case ...",
        r.allow_list().line("models.example.com"),
    );
    t.check(
        "allow-list: ... a suffix entry as written ...",
        r.allow_list().line(".internal.example.org"),
    );
    t.check(
        "allow-list: ... the defaults stay ...",
        r.allow_list().line("registry.npmjs.org"),
    );
    t.check(
        "allow-list: ... and a host in both lists is once in the file",
        r.allow_list().count(r"^github\.com$") == 1,
    );
    let r = t.render(with_run_pods().set("runPods.egressProxy.allow={only.example.com}"));
    t.check(
        "allow-list: allow replaces the defaults ...",
        r.allow_list().line("only.example.com"),
    );
    t.check(
        "allow-list: ... all of them",
        !r.allow_list().line("registry.npmjs.org"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.egressProxy.extraNoProxy={gateway.models.svc,.internal.example.org}"),
    );
    t.check(
        "NO_PROXY: extraNoProxy follows the loopback names",
        r.run_pod().env_is(
            "NO_PROXY",
            "localhost,127.0.0.1,gateway.models.svc,.internal.example.org",
        ),
    );
    t.check(
        "NO_PROXY: ... in the lower-case variable too",
        r.run_pod().env_is(
            "no_proxy",
            "localhost,127.0.0.1,gateway.models.svc,.internal.example.org",
        ),
    );
    let r = t.render(with_run_pods().set("topology=split"));
    t.check(
        "split: the proxy is rendered once, beside the front",
        r.doc("Deployment").count("^  name: coder-egress$") == 1,
    );
    t.check(
        "split: ... and the front is still there",
        r.doc("Deployment").has("^  name: coder-front$"),
    );
}
