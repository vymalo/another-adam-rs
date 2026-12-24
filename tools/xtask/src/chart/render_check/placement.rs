//! `workspace.placement`: where /work lives, and whether runs are pinned to a worker (ADR 0002).

use super::*;

const PLACEMENT_ENV: &str = "name: (WORKSPACE_PLACEMENT|WORKER_ID)$";

pub fn run(t: &mut Sheet) {
    // workspace.placement: where /work lives and whether runs are pinned to a worker (ADR 0002).

    let r = t.render(plain());
    t.check(
        "default: no placement env (the golden is the per-pod volume)",
        r.lacks(PLACEMENT_ENV),
    );
    t.check(
        "default: a volumeClaimTemplates volume",
        r.count("^  volumeClaimTemplates:$") == 1,
    );
    t.check(
        "default: no PersistentVolumeClaim object",
        r.lacks("^kind: PersistentVolumeClaim$"),
    );
    t.check(
        "default: the only pod-level volume is the settings file",
        r.volume_names() == ["config"],
    );

    for p in ["isolated", "affinity", "shared"] {
        for n in ["1", "3"] {
            let r = t.render(
                plain()
                    .set(&format!("workspace.placement={p}"))
                    .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
                    .set(&format!("replicaCount={n}")),
            );
            t.check(
                &format!("{p} x{n}: renders the replicas"),
                r.has(&format!("^  replicas: {n}$")),
            );
            t.check(
                &format!("{p} x{n}: WORKSPACE_PLACEMENT={p}"),
                r.sts().has(&format!(r#"^              value: "{p}"$"#)),
            );
            t.check(
                &format!("{p} x{n}: exactly one WORKSPACE_PLACEMENT"),
                r.sts().count("name: WORKSPACE_PLACEMENT$") == 1,
            );
            t.check(
                &format!("{p} x{n}: /work is still the workspace root and mount"),
                r.sts().has("mountPath: /work"),
            );
            t.check(
                &format!("{p} x{n}: the workspace and check settings are unchanged"),
                r.sts().count(WORKSPACE_AND_CHECKS) == 10,
            );
            t.check(&format!("{p} x{n}: still never exposed"), r.lacks("^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)"));
        }
    }

    // WORKER_ID: the pod name (downward API), only where runs are pinned.
    for p in ["isolated", "affinity"] {
        let r = t.render(
            plain()
                .set(&format!("workspace.placement={p}"))
                .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
                .set("replicaCount=3"),
        );
        t.check(
            &format!("{p}: WORKER_ID is set"),
            r.sts().has("^            - name: WORKER_ID$"),
        );
        t.check(
            &format!("{p}: WORKER_ID reads metadata.name (the stable pod name)"),
            r.sts().has("fieldPath: metadata.name"),
        );
        t.check(
            &format!("{p}: exactly one WORKER_ID"),
            r.sts().count("name: WORKER_ID$") == 1,
        );
    }
    let r = t.render(
        plain()
            .set("workspace.placement=shared")
            .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
            .set("replicaCount=3"),
    );
    t.check(
        "shared: no WORKER_ID (runs are not pinned)",
        r.sts().lacks("name: WORKER_ID$"),
    );

    // Volumes: isolated is a claim per pod; affinity and shared are one ReadWriteMany claim.
    let r = t.render(
        plain()
            .set("workspace.placement=isolated")
            .set("replicaCount=3"),
    );
    t.check(
        "isolated: per-pod volumeClaimTemplates on the persistence class",
        r.sts().has(r#"storageClassName: "longhorn""#),
    );
    t.check(
        "isolated: one claim template, ReadWriteOnce",
        r.sts().count("^          - ReadWriteOnce$") == 1,
    );
    t.check(
        "isolated: no shared claim object",
        r.lacks("^kind: PersistentVolumeClaim$"),
    );
    t.check(
        "isolated: the only pod-level volume is the settings file",
        r.volume_names() == ["config"],
    );

    for p in ["affinity", "shared"] {
        let r = t.render(
            plain()
                .set(&format!("workspace.placement={p}"))
                .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
                .set("replicaCount=3"),
        );
        t.check(
            &format!("{p}: exactly one PersistentVolumeClaim"),
            r.count("^kind: PersistentVolumeClaim$") == 1,
        );
        t.check(
            &format!("{p}: the claim is ReadWriteMany"),
            r.doc("PersistentVolumeClaim").has("^    - ReadWriteMany$"),
        );
        t.check(
            &format!("{p}: the claim uses workspace.sharedVolume.storageClass"),
            r.doc("PersistentVolumeClaim")
                .has(&format!(r#"storageClassName: "{RWX_CLASS}""#)),
        );
        t.check(
            &format!("{p}: the claim is named <release>-work"),
            r.doc("PersistentVolumeClaim").has("^  name: coder-work$"),
        );
        t.check(
            &format!("{p}: the claim is kept on helm uninstall"),
            r.doc("PersistentVolumeClaim")
                .has("helm.sh/resource-policy: keep"),
        );
        t.check(
            &format!("{p}: the StatefulSet mounts that claim as work"),
            r.sts().has("^            claimName: coder-work$"),
        );
        t.check(
            &format!("{p}: no per-pod volumeClaimTemplates"),
            r.sts().lacks("volumeClaimTemplates:"),
        );
        t.check(
            &format!("{p}: the default shared claim size is 50Gi"),
            r.doc("PersistentVolumeClaim").has(r#"storage: "50Gi""#),
        );
    }

    // An existing claim is used as it is: the chart creates none.
    for p in ["affinity", "shared"] {
        let r = t.render(
            plain()
                .set(&format!("workspace.placement={p}"))
                .set("workspace.sharedVolume.existingClaim=my-rwx")
                .set("replicaCount=2"),
        );
        t.check(
            &format!("{p}: existingClaim creates no PersistentVolumeClaim"),
            r.lacks("^kind: PersistentVolumeClaim$"),
        );
        t.check(
            &format!("{p}: existingClaim is the claim mounted"),
            r.sts().has("^            claimName: my-rwx$"),
        );
    }
    let r = t.render(
        plain()
            .set("workspace.placement=shared")
            .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
            .set("workspace.sharedVolume.size=200Gi")
            .set("workspace.sharedVolume.accessModes={ReadWriteMany,ReadWriteOnce}"),
    );
    t.check(
        "shared: the claim size is values-driven",
        r.doc("PersistentVolumeClaim").has(r#"storage: "200Gi""#),
    );
    t.check(
        "shared: the access modes are values-driven",
        r.doc("PersistentVolumeClaim")
            .count("^    - (ReadWriteMany|ReadWriteOnce)$")
            == 2,
    );
    t.renders(
        "isolated ignores workspace.sharedVolume (nothing to set)",
        plain()
            .set("workspace.placement=isolated")
            .set("replicaCount=2"),
    );

    // The placement is trimmed and case-folded, as the binary parses it.
    let r = t.render(plain().string("workspace.placement= Isolated "));
    t.check(
        "a padded, mixed-case placement is normalised",
        r.sts().has(r#"^              value: "isolated"$"#),
    );

    // A combined pod that runs no workers reads neither variable, and needs no placement to scale.
    let r = t.render(
        plain()
            .set("config.role=control-plane")
            .set("workspace.placement=isolated")
            .set("replicaCount=3")
            .set("externalSecrets.properties.modelApiKey=null")
            .set("externalSecrets.properties.githubToken=null"),
    );
    t.check(
        "a control plane gets no placement env",
        r.lacks(PLACEMENT_ENV),
    );
    t.renders(
        "a control plane with replicaCount=3 needs no placement",
        plain()
            .set("config.role=control-plane")
            .set("replicaCount=3")
            .set("externalSecrets.properties.modelApiKey=null")
            .set("externalSecrets.properties.githubToken=null"),
    );

    // topology=split: the placement goes to the worker StatefulSet only; the front has no volume or env.
    for p in ["isolated", "affinity", "shared"] {
        let r = t.render(
            plain()
                .set("topology=split")
                .set("front.replicas=2")
                .set(&format!("workspace.placement={p}"))
                .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
                .set("replicaCount=3"),
        );
        t.check(
            &format!("split + {p}: the worker has the placement"),
            r.sts().has(&format!(r#"^              value: "{p}"$"#)),
        );
        t.check(
            &format!("split + {p}: the worker runs 3 replicas"),
            r.sts().has("^  replicas: 3$"),
        );
        t.check(
            &format!("split + {p}: the worker is still ROLE=worker"),
            r.sts().has(r#"value: "worker""#),
        );
        t.check(
            &format!("split + {p}: the front has no placement env, volume or claim"),
            r.raw_doc("Deployment")
                .lacks(&format!("{PLACEMENT_ENV}|claimName|mountPath: /work")),
        );
        t.check(
            &format!("split + {p}: the front is still a control plane"),
            r.doc("Deployment").has(r#"value: "control-plane""#),
        );
    }
    let r = t.render(
        plain()
            .set("topology=split")
            .set("workspace.placement=isolated")
            .set("replicaCount=3"),
    );
    t.check(
        "split + isolated: the StatefulSet identity equals the combined one (the PVCs are reused)",
        r.keeps_identity(),
    );

    // Guards.
    let e = t.error(plain().set("replicaCount=3"));
    t.refused(
        "replicaCount=3 with an empty placement fails",
        plain().set("replicaCount=3"),
    );
    t.check(
        "the replicaCount error names workspace.placement",
        e.has("needs workspace.placement"),
    );
    t.refused(
        "split with replicaCount=3 and an empty placement fails",
        plain().set("topology=split").set("replicaCount=3"),
    );
    let e = t.error(plain().set("workspace.placement=bogus"));
    t.refused(
        "an unknown placement fails",
        plain().set("workspace.placement=bogus"),
    );
    t.check(
        "the unknown-placement error lists the accepted values and the value",
        e.has(r#"must be one of shared, affinity or isolated.*"bogus""#),
    );
    let e = t.error(plain().set("workspace.placement=a2a-only"));
    t.refused(
        "a2a-only fails for the coder",
        plain().set("workspace.placement=a2a-only"),
    );
    t.check(
        "the a2a-only error says the coder refuses it",
        e.has("a2a-only is refused for the coder"),
    );
    t.refused(
        "a2a-only fails even with one replica and a shared class",
        plain()
            .set("workspace.placement=a2a-only")
            .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}")),
    );
    for p in ["affinity", "shared"] {
        let e = t.error(plain().set(&format!("workspace.placement={p}")));
        t.refused(
            &format!("{p} without a storage class or an existing claim fails"),
            plain().set(&format!("workspace.placement={p}")),
        );
        t.check(
            &format!("{p}: the error names workspace.sharedVolume"),
            e.has("workspace.sharedVolume.storageClass"),
        );
    }
    t.renders(
        "an empty placement string is the unset default",
        plain().set("workspace.placement="),
    );
}
