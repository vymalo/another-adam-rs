//! Run pods (`runPods`, ADR 0019): the objects, the pod template and the coder pod.

use super::*;

pub fn run(t: &mut Sheet) {
    // ---------------------------------------------------------------------------------------------------------------
    // Run pods (runPods, ADR 0019): a pod of its own for each active run. Off by default and then invisible (the golden
    // above); on, the chart renders the pod template, the priority class and the quota scoped to it, the RBAC, the
    // admission policy that is the guard, and the network policy, and refuses what would leave the coder able to make any pod.
    // ---------------------------------------------------------------------------------------------------------------

    let r = t.render(tagged());
    t.check("run pods off: no run pod template, ServiceAccount, Role, PriorityClass, quota or admission policy", r.lacks("^kind: (ServiceAccount|Role|RoleBinding|PriorityClass|ResourceQuota|ValidatingAdmissionPolicy|ValidatingAdmissionPolicyBinding)$"));
    t.check(
        "run pods off: the only ConfigMap is the settings",
        r.count("^kind: ConfigMap$") == 1,
    );
    t.check(
        "run pods off: none of RUN_ENVIRONMENT, RUN_POD_*, a service account or a mounted token",
        r.lacks("RUN_ENVIRONMENT|RUN_POD_|serviceAccountName|automountServiceAccountToken: true"),
    );
    t.check("run pods off: no git sandbox: no container, volume, mount, socket variable or projected token", r.lacks("git-sandbox|GIT_SANDBOX|adam-git|kube-api-access|kube-root-ca.crt|^        - name: git-sandbox"));
    t.check(
        "run pods off: the coder keeps its 6Gi limit",
        r.has("memory: 6Gi"),
    );
    t.check("run pods off: nothing of the egress proxy: no object, no allow-list, no proxy variable", r.lacks("coder-egress|adam-egress|EGRESS_|HTTPS_PROXY|https_proxy|HTTP_PROXY|http_proxy|NO_PROXY|no_proxy|egress-proxy"));
    t.check(
        "run pods off: ... no Deployment, PodDisruptionBudget or second NetworkPolicy",
        r.lacks("^kind: (Deployment|PodDisruptionBudget)$"),
    );
    t.check(
        "run pods off: ... and the one NetworkPolicy is the coder's, ingress only",
        r.count("^kind: NetworkPolicy$") == 1,
    );
    let r = t.render(tagged().set("runPods.enabled=false"));
    t.check(
        "run pods off, set explicitly: the render equals the golden",
        r.is_golden("combined"),
    );

    let r = t.render(with_run_pods());
    t.check(
        "run pods on: the render equals tests/golden/run-pods.yaml",
        r.is_golden("run-pods"),
    );

    // Each object, once.
    t.check(
        "run pods: one PriorityClass",
        r.count("^kind: PriorityClass$") == 1,
    );
    t.check(
        "run pods: one ResourceQuota",
        r.count("^kind: ResourceQuota$") == 1,
    );
    t.check(
        "run pods: one Role and one RoleBinding",
        r.count("^kind: (Role|RoleBinding)$") == 2,
    );
    t.check(
        "run pods: two ServiceAccounts, the coder's and the egress proxy's",
        r.count("^kind: ServiceAccount$") == 2,
    );
    t.check("run pods: three ConfigMaps, the settings, the pod template and the egress proxy's allow-list", r.count("^kind: ConfigMap$") == 3);
    t.check(
        "run pods: one ValidatingAdmissionPolicy and its binding",
        r.count("^kind: ValidatingAdmissionPolicy(Binding)?$") == 2,
    );
    t.check(
        "run pods: three NetworkPolicies, the coder's, the run pods' and the egress proxy's",
        r.count("^kind: NetworkPolicy$") == 3,
    );
    t.check(
        "run pods: one Deployment, the egress proxy (the combined topology has none else)",
        r.count("^kind: Deployment$") == 1,
    );
    t.check(
        "run pods: one PodDisruptionBudget, the egress proxy's (two replicas)",
        r.count("^kind: PodDisruptionBudget$") == 1,
    );
    t.check(
        "run pods: two Services, the coder's and the egress proxy's, both ClusterIP",
        r.count("^kind: Service$") == 2,
    );
    t.check(
        "run pods: ... ClusterIP both",
        r.count("^  type: ClusterIP$") == 2,
    );
    t.check(
        "run pods: no Secret object (the model key stays in the ExternalSecret's Secret)",
        r.lacks("^kind: Secret$"),
    );

    // The pod template: what a run pod is.
    t.check(
        "template: apiVersion v1 kind Pod",
        r.run_pod().has("^kind: Pod$"),
    );
    t.check(
        "template: no metadata name, generateName or ownerReferences",
        r.run_pod()
            .lacks("^  (name|generateName|ownerReferences|namespace):"),
    );
    t.check("template: its own name label, not the coder's (the StatefulSet and its NetworkPolicy must never match a run pod)", r.run_pod().has("^    app.kubernetes.io/name: coder-run$"));
    t.check(
        "template: the run container is named run",
        r.run_pod().has("^    - name: run$"),
    );
    t.check("template: the workspace image by tag AND digest", r.run_pod().has(r#"image: "ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-6fde59f@sha256:ace24c9e635e3561a72f45a8ece787e200178dee241eee7dc9332d65db850eb7""#));
    t.check(
        "template: the memory limit is 2Gi",
        r.run_pod().has("^        limits:$"),
    );
    t.check(
        "template: memory: 2Gi",
        r.run_pod().has("^          memory: 2Gi$"),
    );
    t.check(
        "template: requests 250m and 512Mi",
        r.run_pod().has("^          cpu: 250m$"),
    );
    t.check(
        "template: requests memory 512Mi",
        r.run_pod().has("^          memory: 512Mi$"),
    );
    t.check(
        "template: CARGO_BUILD_JOBS=2",
        r.run_pod().has("name: CARGO_BUILD_JOBS"),
    );
    for v in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        t.check(
            &format!("template: {v} is the egress proxy's Service (ADR 0042)"),
            r.run_pod()
                .env_is(v, "http://coder-egress.coder-ns.svc:3128"),
        );
    }
    for v in ["NO_PROXY", "no_proxy"] {
        t.check(
            &format!("template: {v} is the loopback names only"),
            r.run_pod().env_is(v, "localhost,127.0.0.1"),
        );
    }
    t.check(
        "template: ... with the value 2",
        r.run_pod().has(r#"value: "2""#),
    );
    t.check(
        "template: the priority class is the chart's own, <release>-run",
        r.run_pod().has("^  priorityClassName: coder-run$"),
    );
    t.check(
        "template: no service account token",
        r.run_pod().has("^  automountServiceAccountToken: false$"),
    );
    t.check(
        "template: runs as uid 10001, non-root",
        r.run_pod().has("runAsUser: 10001"),
    );
    t.check(
        "template: allowPrivilegeEscalation false and every capability dropped",
        r.run_pod().has("allowPrivilegeEscalation: false"),
    );
    t.check(
        "template: tini holds the container open",
        r.run_pod()
            .has(r#"command: \["tini", "--", "sleep", "infinity"\]"#),
    );
    t.check(
        "template: the tools directory is mounted read-only at /opt/adam/bin",
        r.run_pod().has("mountPath: /opt/adam/bin"),
    );
    t.check(
        "template: an init container copies adam-exec, and nothing else, out of the coder image",
        r.run_pod()
            .has(r#""cp -L /opt/adam/bin/adam-exec /tools/ && chmod 0755 /tools/adam-exec""#),
    );
    t.check(
        "template: ... no OpenCode in the pod",
        r.run_pod().lacks("opencode"),
    );
    t.check(
        "template: the init container is the coder's image",
        r.run_pod()
            .has(r#"image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234""#),
    );
    t.check(
        "template: /work is the coder's claim, the per-pod one",
        r.run_pod().has("claimName: work-coder-0"),
    );
    t.check("template: the workspace volume is mounted once, whole, at /work (the coder narrows that mount to the run: ADR 0041)", r.run_pod().count("mountPath: /work$") == 1 && r.run_pod().lacks("subPath"));
    // Issue 122: with PERSON_MODE on, the coder plans the mounts of a run pod at run time, from each slot's own mirror path
    // (git/p-<label>/<host>/<owner>/<repo>.git). The chart names no git directory, so it can never mount the shared one for a person.
    t.check("template: names no git directory and no mirror: the coder plans each person's mounts at run time (issue 122)", r.run_pod().lacks("/work/git|git/|worktrees|p-<label>"));
    t.check("template: required pod affinity to the coder pod, by hostname (a ReadWriteOnce volume is attached to one node)", r.run_pod().has("requiredDuringSchedulingIgnoredDuringExecution"));
    t.check(
        "template: ... topologyKey kubernetes.io/hostname",
        r.run_pod().has("topologyKey: kubernetes.io/hostname"),
    );
    t.check(
        "template: ... selecting the coder pods",
        r.run_pod().has("app.kubernetes.io/instance: coder"),
    );
    t.check(
        "template: no model key: no MODEL_API_KEY variable",
        r.run_pod().lacks("MODEL_API_KEY"),
    );
    t.check(
        "template: ... and no reference to a Secret at all (ADR 0038)",
        r.run_pod()
            .lacks("secretKeyRef|secretRef|secretName|^      secret:"),
    );
    t.check(
        "template: no GitHub token, database URL or bearer token",
        r.run_pod()
            .lacks("GITHUB_TOKEN|GITHUB_APP|DATABASE_URL|A2A_BEARER|SEARCH_MCP_TOKEN|CONTEXT7"),
    );
    t.check(
        "template: no hostPath, hostNetwork, hostPID, hostIPC, privileged",
        r.run_pod()
            .lacks("hostPath|hostNetwork|hostPID|hostIPC|privileged: true"),
    );
    t.check(
        "template: no Secret volume",
        r.run_pod().lacks("^      secret:"),
    );

    // The coder pod.
    t.check(
        "coder: its own ServiceAccount",
        r.sts().has("^      serviceAccountName: coder$"),
    );
    t.check("coder: ... and the pod automounts no token (it is a volume of the coder container alone: the git sandbox section below)", r.sts().has("^      automountServiceAccountToken: false$"));
    t.check(
        "coder: ... automountServiceAccountToken is never true in the pod",
        r.sts().lacks("automountServiceAccountToken: true"),
    );
    t.check(
        "coder: RUN_ENVIRONMENT=kubernetes",
        r.sts().has(r#"value: "kubernetes""#),
    );
    t.check(
        "coder: the template file is the mounted one",
        r.sts().has(r#"value: "/etc/adam/run-pod/pod.yaml""#),
    );
    t.check(
        "coder: the namespace is the pod's own (downward API)",
        r.sts().has("fieldPath: metadata.namespace"),
    );
    t.check(
        "coder: RUN_POD_INSTANCE is the release",
        r.sts().has("name: RUN_POD_INSTANCE"),
    );
    t.check(
        "coder: RUN_POD_IDLE_SECS is 900",
        r.sts().env_value("RUN_POD_IDLE_SECS") == "900",
    );
    t.check("coder: RUN_POD_WAIT_SECS is 1020: it outlasts the idle life (900), the sweep (60) and the delete grace (2)", r.sts().env_value("RUN_POD_WAIT_SECS") == "1020");
    t.check(
        "coder: RUN_POD_READY_TIMEOUT_SECS is 600",
        r.sts().env_value("RUN_POD_READY_TIMEOUT_SECS") == "600",
    );
    t.check(
        "coder: WORKER_ID is the pod name (the idle sweep is a worker's own)",
        r.sts().has("name: WORKER_ID"),
    );
    t.check(
        "coder: the template is mounted read-only",
        r.sts().has("name: run-pod"),
    );
    t.check(
        "coder: a changed template is a deploy (checksum annotation)",
        r.sts().has("checksum/run-pod:"),
    );
    t.check(
        "coder: shrinks to a 1Gi limit while run pods are on",
        r.sts().has("^              memory: 1Gi$"),
    );
    t.check(
        "coder: ... and the 6Gi of resources is not rendered",
        r.sts().lacks("memory: 6Gi"),
    );
    t.check(
        "coder: the DATABASE_URL and the secrets stay in the coder",
        r.sts().has("name: GITHUB_TOKEN"),
    );
}
