//! `topology=split`: a front Deployment (a control plane, no volume) and the worker StatefulSet.

use super::*;

const MEMORY: [&str; 3] = [
    "config.siMemoryDir=/memory",
    "workspace.placement=isolated",
    "workspace.sharedVolume.storageClass=longhorn-rwx",
];

pub fn run(t: &mut Sheet) {
    // topology=split: a front Deployment (control plane, no volume) and the worker StatefulSet.
    let r = t.render(plain().set("topology=split"));
    t.check("split: one Deployment", r.count("^kind: Deployment$") == 1);
    t.check(
        "split: one StatefulSet",
        r.count("^kind: StatefulSet$") == 1,
    );
    t.check(
        "split: exactly one Service",
        r.count("^kind: Service$") == 1,
    );
    t.check(
        "split: still never exposed",
        r.lacks("^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)"),
    );
    t.check(
        "split: the Service is still named coder (the orchestrator's URL is unchanged)",
        r.doc("Service").has("^  name: coder$"),
    );
    t.check(
        "split: the Service selects the front pods",
        r.doc("Service")
            .has("^    app.kubernetes.io/name: coder-front$"),
    );
    t.check(
        "split: the agent card URL is still the Service",
        r.has("http://coder.coder-ns.svc.cluster.local:8080/"),
    );
    t.check(
        "split: the Deployment is the front",
        r.doc("Deployment").has("^  name: coder-front$"),
    );
    t.check(
        "split: the Deployment is a control plane",
        r.doc("Deployment").has(r#"value: "control-plane""#),
    );
    t.check(
        "split: the Deployment has no volume but its settings",
        r.raw_doc("Deployment")
            .lacks("volumeClaimTemplates:|mountPath: /work|claimName"),
    );
    t.check(
        "split: the Deployment has no model or GitHub settings",
        r.doc("Deployment").lacks(MODEL_AND_GITHUB),
    );
    t.check(
        "split: the Deployment has no workspace or check settings",
        r.doc("Deployment").lacks(WORKSPACE_AND_CHECKS),
    );
    t.check(
        "split: the Deployment allows no local-process MCP server",
        r.doc("Deployment").lacks("name: MCP_ALLOW_STDIO"),
    );
    t.check(
        "split: the worker StatefulSet allows them",
        r.sts().has("name: MCP_ALLOW_STDIO"),
    );
    t.check(
        "split: the Deployment keeps the A2A tokens, the database and the public URL",
        r.doc("Deployment").count(FRONT_ENV) == 3,
    );
    t.check(
        "split: the Deployment uses /healthz for all three probes",
        r.doc("Deployment").count("path: /healthz") == 3,
    );
    t.check(
        "split: the Deployment runs as uid 10001, non-root",
        r.doc("Deployment").has("runAsUser: 10001"),
    );
    t.check(
        "split: the Deployment uses the same image",
        r.doc("Deployment")
            .has(r#"image: "ghcr.io/vymalo/another-adam-rs/coder:"#),
    );
    t.check(
        "split: the StatefulSet is still named coder and is the worker",
        r.sts().has(r#"value: "worker""#),
    );
    t.check(
        "split: the worker mounts /work",
        r.sts().has("mountPath: /work"),
    );
    t.check(
        "split: the worker has neither the A2A tokens nor the public URL",
        r.sts().lacks("name: (A2A_BEARER_TOKENS|PUBLIC_URL)$"),
    );
    t.check(
        "split: the worker keeps the database",
        r.sts().has("name: DATABASE_URL$"),
    );
    t.check(
        "split: the worker gets the model and GitHub settings",
        r.sts().count(MODEL_AND_GITHUB) == 4,
    );
    t.check(
        "split: the worker gets the workspace and check settings",
        r.sts().count(WORKSPACE_AND_CHECKS) == 10,
    );
    t.check(
        "split: the worker keeps one replica",
        r.sts().has("^  replicas: 1$"),
    );
    t.check(
        "split: the StatefulSet identity equals the combined one (the PVC is reused)",
        r.keeps_identity(),
    );
    t.check(
        "split: the ExternalSecret carries all three keys",
        r.doc("ExternalSecret").count("secretKey:") == 3,
    );
    t.check(
        "split: the NetworkPolicy lists the worker's name",
        r.doc("NetworkPolicy").has("^          - coder$"),
    );
    t.check(
        "split: the NetworkPolicy lists the front's name",
        r.doc("NetworkPolicy").has("^          - coder-front$"),
    );
    t.check(
        "split: the NetworkPolicy still restricts ingress only",
        r.lacks("^    - Egress$"),
    );
    t.check(
        "split: no PodDisruptionBudget for one front replica",
        r.lacks("^kind: PodDisruptionBudget$"),
    );
    t.check(
        "split: an unset config.role is not rendered as ROLE=all",
        r.lacks(r#"value: "all""#),
    );

    let r = t.render(plain().set("topology=split").set("front.replicas=2"));
    t.check(
        "split: two front replicas render a PodDisruptionBudget",
        r.has("^kind: PodDisruptionBudget$"),
    );
    t.check(
        "split: the PodDisruptionBudget keeps one front pod",
        r.doc("PodDisruptionBudget").has("^  minAvailable: 1$"),
    );
    t.check(
        "split: the front replicas are values-driven",
        r.doc("Deployment").has("^  replicas: 2$"),
    );
    t.check(
        "split: the worker stays at one replica",
        r.sts().has("^  replicas: 1$"),
    );

    // Guards: a bad topology, a role set by hand in split, and more than one worker stop the render.
    t.refused(
        "topology=bogus fails to render",
        plain().set("topology=bogus"),
    );
    t.refused(
        "split with config.role=worker fails to render",
        plain().set("topology=split").set("config.role=worker"),
    );
    t.refused(
        "split with config.role=control-plane fails to render",
        plain()
            .set("topology=split")
            .set("config.role=control-plane"),
    );
    t.refused(
        "split with replicaCount=2 fails to render without a workspace.placement",
        plain().set("topology=split").set("replicaCount=2"),
    );
    t.refused(
        "combined with replicaCount=2 fails to render without a workspace.placement",
        plain().set("replicaCount=2"),
    );
    t.refused(
        "a memory claim with replicaCount=2 is refused (an agent is a single main process)",
        plain()
            .sets(&MEMORY)
            .set("config.siMemoryClaim=memory")
            .set("replicaCount=2"),
    );
    t.renders(
        "a memory claim with replicaCount=1 renders",
        plain().sets(&MEMORY).set("config.siMemoryClaim=memory"),
    );
    t.renders(
        "a per-pod memory (no claim) with replicaCount=2 renders",
        plain().sets(&MEMORY).set("replicaCount=2"),
    );
    t.refused(
        "split needs the worker secrets",
        plain()
            .set("topology=split")
            .set("externalSecrets.properties.githubToken=null"),
    );
}
