//! The values of the run pods, and what is refused.

use super::*;

const SHARED: [&str; 2] = [
    "workspace.placement=shared",
    "workspace.sharedVolume.storageClass=rwx",
];

pub fn run(t: &mut Sheet) {
    let r = t.render(
        with_run_pods()
            .set("runPods.resources.limits.memory=3Gi")
            .set("runPods.resources.requests.memory=1Gi")
            .set("runPods.cargoBuildJobs=4")
            .set("runPods.extraEnv.RUSTFLAGS=-Cdebuginfo=0"),
    );
    t.check(
        "values: the run pod's memory limit",
        r.run_pod().has("^          memory: 3Gi$"),
    );
    t.check(
        "values: ... its request",
        r.run_pod().has("^          memory: 1Gi$"),
    );
    t.check(
        "values: ... CARGO_BUILD_JOBS",
        r.run_pod().has(r#"value: "4""#),
    );
    t.check(
        "values: ... extra environment",
        r.run_pod().has("name: RUSTFLAGS"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.quota.pods=2")
            .set("runPods.quota.limitsMemory=4Gi")
            .set("runPods.idleSecs=60")
            .set("runPods.waitSecs=122")
            .set("runPods.readyTimeoutSecs=900"),
    );
    t.check(
        "values: the quota",
        r.named("ResourceQuota", "coder-run-pods")
            .has(r#"pods: "2""#),
    );
    t.check(
        "values: ... its memory",
        r.named("ResourceQuota", "coder-run-pods")
            .has(r#"limits.memory: "4Gi""#),
    );
    t.check(
        "values: the idle timeout",
        r.sts().has("name: RUN_POD_IDLE_SECS"),
    );
    let r = t.render(with_run_pods().set("runPods.coderResources=null"));
    t.check(
        "values: no coderResources: the coder keeps its resources",
        r.sts().has("^              memory: 6Gi$"),
    );
    let r = t.render(with_run_pods().set("runPods.coderResources.limits.memory=2Gi"));
    t.check(
        "values: coderResources is values-driven",
        r.sts().has("^              memory: 2Gi$"),
    );
    let r = t.render(with_run_pods().set("runPods.priorityClassName=my-class"));
    t.check(
        "priority class named: the chart renders none",
        r.lacks("^kind: PriorityClass$"),
    );
    t.check(
        "priority class named: the template",
        r.run_pod().has("^  priorityClassName: my-class$"),
    );
    t.check(
        "priority class named: the quota",
        r.named("ResourceQuota", "coder-run-pods")
            .has("^          - my-class$"),
    );
    t.check(
        "priority class named: the policy",
        r.policy()
            .contains("object.spec.priorityClassName == 'my-class'"),
    );
    let r = t.render(with_run_pods().set("runPods.serviceAccount.name=my-sa"));
    t.check(
        "service account named: the chart renders none of the coder's (the proxy's own stays)",
        r.count("^kind: ServiceAccount$") == 1,
    );
    t.check(
        "service account named: ... the one that stays is the proxy's",
        r.named("ServiceAccount", "coder-egress")
            .has("automountServiceAccountToken: false"),
    );
    t.check(
        "service account named: the coder pod uses it",
        r.sts().has("^      serviceAccountName: my-sa$"),
    );
    t.check(
        "service account named: the binding is to it",
        r.named("RoleBinding", "coder-run-pods").has("name: my-sa$"),
    );
    t.check(
        "service account named: the policy is matched to it",
        r.policy().contains("system:serviceaccount:coder-ns:my-sa"),
    );
    let r = t.render(with_run_pods().set("externalSecrets.targetSecretName=model-secrets"));
    t.check(
        "a named target Secret: the policy names no Secret (a run pod reads none)",
        r.policy().lacks_text("model-secrets"),
    );
    t.check(
        "... and the template does not reference that Secret",
        r.run_pod().lacks("model-secrets"),
    );
    t.check(
        "... and still no Secret volume",
        r.policy().lacks_text("has(v.secret)"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.admissionPolicy.extraAllowedImages={registry.example/extra:1}"),
    );
    t.check(
        "policy: extra allowed images are values-driven",
        r.policy().contains("'registry.example/extra:1'"),
    );
    let r = t.render(
        with_run_pods()
            .set("runPods.toolsImage.repository=registry.example/tools")
            .set("runPods.toolsImage.tag=9"),
    );
    t.check(
        "values: the tools image",
        r.run_pod().has(r#"image: "registry.example/tools:9""#),
    );
    t.check(
        "values: ... and the policy allows it",
        r.policy().contains("'registry.example/tools:9'"),
    );
    let r = t.render(with_run_pods().set("runPods.nodeSelector.pool=builds").set("runPods.tolerations[0].key=builds").set("runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].key=pool").set("runPods.nodeAffinity.requiredDuringSchedulingIgnoredDuringExecution.nodeSelectorTerms[0].matchExpressions[0].operator=Exists"));
    t.check(
        "values: node selector, tolerations and node affinity are in the template",
        r.run_pod().has("pool: builds"),
    );
    t.check(
        "values: ... node affinity",
        r.run_pod().has("nodeAffinity:"),
    );
    t.check(
        "values: ... together with the pod affinity to the coder",
        r.run_pod().has("podAffinity:"),
    );

    // The shared volume: no pod affinity, the shared claim.
    let r = t.render(with_run_pods().sets(&SHARED).set("replicaCount=3"));
    t.check(
        "shared volume: the run pod mounts the shared claim",
        r.run_pod().has("claimName: coder-work"),
    );
    t.check(
        "shared volume: no pod affinity (every node can mount a ReadWriteMany volume)",
        r.run_pod().lacks("podAffinity"),
    );
    t.check(
        "shared volume: the policy allows that claim",
        r.policy()
            .contains("v.persistentVolumeClaim.claimName == 'coder-work'"),
    );
    let r = t.render(
        with_run_pods()
            .set("workspace.placement=affinity")
            .set("workspace.sharedVolume.storageClass=rwx")
            .set("replicaCount=2"),
    );
    t.check(
        "affinity placement: two replicas are fine with run pods",
        r.sts().count("^  replicas: 2$") == 1,
    );
    let r = t.render(
        with_run_pods()
            .set("workspace.placement=shared")
            .set("workspace.sharedVolume.existingClaim=mine"),
    );
    t.check(
        "an existing claim is the one the run pod mounts",
        r.run_pod().has("claimName: mine"),
    );

    // A control plane starts no commands: nothing of it.
    let r = t.render(with_run_pods().set("config.role=control-plane"));
    t.check("control plane: no run pod objects", r.lacks("^kind: (ServiceAccount|Role|RoleBinding|PriorityClass|ResourceQuota|ValidatingAdmissionPolicy|ValidatingAdmissionPolicyBinding)$"));
    t.check(
        "control plane: no RUN_ENVIRONMENT and no service account",
        r.lacks("RUN_ENVIRONMENT|serviceAccountName"),
    );
    t.check("control plane: nothing of the egress proxy (it starts no commands)", r.lacks("coder-egress|adam-egress|EGRESS_|_PROXY|_proxy|^kind: (Deployment|PodDisruptionBudget)$"));
    let r = t.render(with_run_pods().set("topology=split"));
    t.check(
        "split: the worker has the service account",
        r.sts().has("^      serviceAccountName: coder$"),
    );
    t.check(
        "split: the front has none and mounts no token",
        r.named("Deployment", "coder-front")
            .lacks("serviceAccountName"),
    );
    t.check(
        "split: ... automountServiceAccountToken false on the front",
        r.named("Deployment", "coder-front")
            .has("automountServiceAccountToken: false"),
    );

    // Refusals.
    t.refused(
        "refused: runPods.enabled that is not a boolean",
        with_run_pods().string("runPods.enabled=maybe"),
    );
    let e = t.error(with_run_pods().set("runPods.admissionPolicy.enabled=false"));
    t.refused(
        "refused: no admission policy unless acknowledged",
        with_run_pods().set("runPods.admissionPolicy.enabled=false"),
    );
    t.check("... the error says why", e.has("disableAcknowledged"));
    let r = t.render(
        with_run_pods()
            .set("runPods.admissionPolicy.enabled=false")
            .set("runPods.admissionPolicy.disableAcknowledged=true"),
    );
    t.check(
        "acknowledged: no admission policy is rendered",
        r.lacks("^kind: ValidatingAdmissionPolicy"),
    );
    t.check("acknowledged: the rest is", r.has("^kind: ResourceQuota$"));
    let e = t.error(with_run_pods().kube("1.36.0"));
    t.refused(
        "refused: Kubernetes before 1.37 (the chart's floor, ADR 0080)",
        with_run_pods().kube("1.36.0"),
    );
    t.check("... the error names 1.37", e.has("1.37"));
    t.renders("Kubernetes 1.37 is enough", with_run_pods().kube("1.37.0"));
    let e = t.error(with_run_pods().set("replicaCount=2"));
    t.refused(
        "refused: two workers on per-pod ReadWriteOnce volumes",
        with_run_pods().set("replicaCount=2"),
    );
    t.check(
        "... the error says a run pod mounts one claim",
        e.has("mounts one claim"),
    );
    t.refused(
        "refused: isolated placement with two workers",
        with_run_pods()
            .set("workspace.placement=isolated")
            .set("replicaCount=2"),
    );
    // A run pod gets no model key (ADR 0038), so run pods no longer need the ExternalSecret.
    t.renders(
        "runPods.enabled without externalSecrets renders",
        with_run_pods().set("externalSecrets.enabled=false"),
    );
    let r = t.render(with_run_pods().set("externalSecrets.enabled=false"));
    t.check(
        "runPods.enabled without externalSecrets: the run pod template is there",
        r.has("^kind: ConfigMap$"),
    );
    t.check(
        "runPods.enabled without externalSecrets: ... and there is no ExternalSecret",
        r.lacks("^kind: ExternalSecret$"),
    );
    t.check(
        "runPods.enabled without externalSecrets: ... and still no Secret in the run pod template",
        r.run_pod()
            .lacks("secretKeyRef|secretRef|secretName|MODEL_API_KEY"),
    );
    t.refused(
        "refused: a model key in extraEnv",
        with_run_pods().set("runPods.extraEnv.MODEL_API_KEY=x"),
    );
    t.refused(
        "refused: a bad image digest",
        with_run_pods().set("runPods.image.digest=sha256:abc"),
    );
    t.refused(
        "refused: no memory limit (the quota would refuse every pod)",
        with_run_pods().set("runPods.resources.limits.memory=null"),
    );
    t.refused(
        "refused: a quota that is not a quantity",
        with_run_pods().set("runPods.quota.limitsMemory=lots"),
    );
    t.refused(
        "refused: no pods in the quota",
        with_run_pods().set("runPods.quota.pods=0"),
    );
    t.refused(
        "refused: an idle timeout that is not a number",
        with_run_pods().string("runPods.idleSecs=soon"),
    );
    t.refused(
        "refused: a bad container name",
        with_run_pods().set("runPods.container=Run_Container"),
    );
    t.refused(
        "refused: a CIDR that is not one",
        with_run_pods().set("runPods.networkPolicy.clusterCIDRs={everything}"),
    );
    t.refused(
        "refused: an IPv6 range (IPv6 is denied, never allowed)",
        with_run_pods().set("runPods.networkPolicy.clusterCIDRs={fd00::/8}"),
    );
    let e = t.error(with_run_pods().set("runPods.networkPolicy.enabled=false"));
    t.refused(
        "refused: no network policy for the run pods (the old switch would be open egress)",
        with_run_pods().set("runPods.networkPolicy.enabled=false"),
    );
    t.check(
        "... the error says what to use instead",
        e.has("extraEgress"),
    );
    t.check("... and names the ADR", e.has("ADR 0042"));
    t.renders(
        "the old switch set to true is harmless",
        with_run_pods().set("runPods.networkPolicy.enabled=true"),
    );
    t.refused(
        "refused: proxy variables in runPods.extraEnv",
        with_run_pods().set("runPods.extraEnv.HTTPS_PROXY=http://elsewhere:3128"),
    );
    t.refused(
        "refused: ... the lower-case ones too",
        with_run_pods().set("runPods.extraEnv.no_proxy=example.com"),
    );
    let e = t.error(with_run_pods().set("runPods.extraEnv.NO_PROXY=example.com"));
    t.check(
        "... the error points at extraNoProxy",
        e.has("extraNoProxy"),
    );
    let vals = "runPods:\n  egressProxy:\n    allow: []\n    extraAllow: []\n";
    let e = t.error(with_run_pods().values(vals));
    t.refused("refused: an empty allow-list (adam-egress would exit 78 and a run pod would reach nothing)", with_run_pods().values(vals));
    t.check(
        "... the error says no host is allowed",
        e.has("hold no host"),
    );
    let vals = "runPods:\n  egressProxy:\n    allow: []\n    extraAllow: [models.example.com]\n";
    t.renders(
        "an allow-list of extraAllow alone is fine",
        with_run_pods().values(vals),
    );
    for bad in [
        "*.example.com",
        "https://example.com",
        "example.com:443",
        "example.com/path",
        "user@example.com",
        "1.2.3.4",
        "2130706433",
        ".com",
        "exa mple.com",
        "example..com",
        "-a.com",
        "a-.com",
        "",
    ] {
        let vals = &format!(
            r#"runPods:
  egressProxy:
    extraAllow: ["{bad}"]
"#
        );
        t.refused(
            &format!("refused: the allow-list entry '{bad}'"),
            with_run_pods().values(vals),
        );
    }
    t.refused(
        "refused: an allow-list that is not a list",
        with_run_pods().set("runPods.egressProxy.allow=example.com"),
    );
    t.refused(
        "refused: no replicas",
        with_run_pods().set("runPods.egressProxy.replicas=0"),
    );
    t.refused(
        "refused: replicas that are not a number",
        with_run_pods().string("runPods.egressProxy.replicas=two"),
    );
    let vals = "runPods:\n  egressProxy:\n    ports: []\n";
    t.refused(
        "refused: no port (the proxy would allow no CONNECT)",
        with_run_pods().values(vals),
    );
    t.refused(
        "refused: a port out of range",
        with_run_pods().set("runPods.egressProxy.ports={70000}"),
    );
    t.refused(
        "refused: a port that is not a number",
        with_run_pods().set("runPods.egressProxy.ports={https}"),
    );
    t.refused(
        "refused: a NO_PROXY name with a space",
        with_run_pods().set("runPods.egressProxy.extraNoProxy={a b}"),
    );
    t.refused(
        "refused: a NO_PROXY name with a comma (it would be two)",
        with_run_pods().string(r"runPods.egressProxy.extraNoProxy[0]=a.example.com\,b.example.com"),
    );
}
