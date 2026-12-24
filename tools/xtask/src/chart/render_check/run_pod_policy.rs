//! What a run pod may do: the RBAC, the quota, the admission policy and the network policies.

use super::*;

/// The ports of the rule for the internet, in the proxy's network policy.
fn egress_ports(r: &Render) -> Vec<String> {
    r.named("NetworkPolicy", EGRESS)
        .as_str()
        .lines()
        .skip_while(|l| !l.contains("cidr: 0.0.0.0/0"))
        .filter_map(|l| l.trim_start().strip_prefix("port: "))
        .map(str::to_string)
        .collect()
}

pub fn run(t: &mut Sheet) {
    let r = t.render(with_run_pods());
    // The ServiceAccount, the Role and the binding.
    t.check(
        "rbac: the Role may make, find, watch and delete pods",
        r.named("Role", "coder-run-pods")
            .has(r#"resources: \["pods"\]"#),
    );
    t.check(
        "rbac: ... verbs create, delete, get, list, watch",
        r.named("Role", "coder-run-pods")
            .has(r#"verbs: \["create", "delete", "get", "list", "watch"\]"#),
    );
    t.check(
        "rbac: ... and exec in them",
        r.named("Role", "coder-run-pods")
            .has(r#"resources: \["pods/exec"\]"#),
    );
    t.check(
        "rbac: ... the exec verbs",
        r.named("Role", "coder-run-pods")
            .has(r#"verbs: \["create", "get"\]"#),
    );
    t.check(
        "rbac: ... and nothing else: no secrets, configmaps or other kind",
        r.named("Role", "coder-run-pods")
            .lacks(r#"secrets|configmaps|deployments|"\*""#),
    );
    t.check(
        "rbac: the binding is to the coder's ServiceAccount in the release namespace",
        r.named("RoleBinding", "coder-run-pods").has("name: coder$"),
    );
    t.check(
        "rbac: ... in coder-ns",
        r.named("RoleBinding", "coder-run-pods")
            .has("namespace: coder-ns"),
    );
    t.check(
        "rbac: the ServiceAccount mounts no token itself (the coder pod asks for it)",
        r.named("ServiceAccount", "coder")
            .has("automountServiceAccountToken: false"),
    );

    // The quota is scoped by priority class, because a quota cannot select pods by label.
    t.check(
        "quota: the PriorityClass is value 0, preemptionPolicy Never, not the default",
        r.named("PriorityClass", "coder-run").has("^value: 0$"),
    );
    t.check(
        "quota: ... preemptionPolicy Never",
        r.named("PriorityClass", "coder-run")
            .has("^preemptionPolicy: Never$"),
    );
    t.check(
        "quota: ... globalDefault false",
        r.named("PriorityClass", "coder-run")
            .has("^globalDefault: false$"),
    );
    t.check(
        "quota: limits.memory 8Gi",
        r.named("ResourceQuota", "coder-run-pods")
            .has(r#"limits.memory: "8Gi""#),
    );
    t.check(
        "quota: pods 4",
        r.named("ResourceQuota", "coder-run-pods")
            .has(r#"pods: "4""#),
    );
    t.check(
        "quota: scoped by PriorityClass In [coder-run]",
        r.named("ResourceQuota", "coder-run-pods")
            .has("scopeName: PriorityClass"),
    );
    t.check(
        "quota: ... to the chart's class",
        r.named("ResourceQuota", "coder-run-pods")
            .has("^          - coder-run$"),
    );

    // The admission policy: the guard that lets the coder make pods.
    t.check(
        "policy: matched to pods created by the coder's ServiceAccount",
        r.policy()
            .contains("request.userInfo.username == 'system:serviceaccount:coder-ns:coder'"),
    );
    t.check(
        "policy: fails closed",
        r.named("ValidatingAdmissionPolicy", POLICY)
            .has("failurePolicy: Fail"),
    );
    t.check(
        "policy: only CREATE of pods",
        r.named("ValidatingAdmissionPolicy", POLICY)
            .has(r#"operations: \["CREATE"\]"#),
    );
    t.check(
        "policy: refuses a pod without the run label and the managed-by label",
        r.policy()
            .contains("'adam.vymalo.com/run' in object.metadata.labels"),
    );
    t.check(
        "policy: ... or without the priority class",
        r.policy()
            .contains("object.spec.priorityClassName == 'coder-run'"),
    );
    t.check(
        "policy: refuses a secretKeyRef and an envFrom secretRef (ADR 0038)",
        r.policy().contains("!has(e.valueFrom.secretKeyRef)")
            && r.policy().contains("!has(f.secretRef)"),
    );
    t.check(
        "policy: ... and says no Secret volume, secretKeyRef or envFrom in its message",
        r.policy()
            .contains("no Secret volume, no secretKeyRef, no envFrom"),
    );
    t.check("policy: ... or with another image (the run image by digest and the coder's)", r.policy().contains("c.image in ['ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-6fde59f@sha256:ace24c9e635e3561a72f45a8ece787e200178dee241eee7dc9332d65db850eb7', 'ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234']"));
    t.check("policy: ... or a hostPath: only emptyDir and the work claim", r.policy().contains("has(v.emptyDir) || (has(v.persistentVolumeClaim) && v.persistentVolumeClaim.claimName == 'work-coder-0'))"));
    t.check(
        "policy: ... or a Secret as a volume (a run pod mounts no Secret at all)",
        r.policy().lacks_text("has(v.secret)"),
    );
    t.check(
        "policy: ... or any secretKeyRef at all: it names no Secret and no key",
        r.policy()
            .contains("!has(e.valueFrom) || !has(e.valueFrom.secretKeyRef)"),
    );
    t.check("policy: ... and allows no name or key of a Secret (nothing is compared with a Secret's name)", r.policy().lacks_text("secretKeyRef.name"));
    t.check("policy: ... the message says a run pod references no Secret", r.named("ValidatingAdmissionPolicy", POLICY).has(r#"message: "a run pod references no Secret a container can read: no Secret volume, no secretKeyRef, no envFrom""#));
    t.check(
        "run pods reference no Secret at all: the template holds none",
        r.run_pod().has("^kind: Pod$") && r.run_pod().lacks("secretKeyRef|secretRef|secretName"),
    );
    // The policy's expressions, whole: weakening one (`|| true`, `spec.containers` for `variables.containers`) fails a named check.
    t.check("policy (exact): the containers it judges are the containers and the init containers", r.policy().line(r#"      expression: "object.spec.containers + (has(object.spec.initContainers) ? object.spec.initContainers : [])""#));
    t.check("policy (exact): no secretKeyRef and no envFrom Secret, in every container and init container", r.policy().line(r#"    - expression: "variables.containers.all(c, (!has(c.env) || c.env.all(e, !has(e.valueFrom) || !has(e.valueFrom.secretKeyRef))) && (!has(c.envFrom) || c.envFrom.all(f, !has(f.secretRef))))""#));
    t.check("policy (exact): the message says no Secret a container can read", r.policy().line(r#"      message: "a run pod references no Secret a container can read: no Secret volume, no secretKeyRef, no envFrom""#));
    t.check("policy (exact): no pull secret when the chart sets none", r.policy().line(r#"    - expression: "!has(object.spec.imagePullSecrets) || size(object.spec.imagePullSecrets) == 0""#));
    let r = t.render(
        with_run_pods()
            .set("imagePullSecrets[0].name=regcred")
            .set("imagePullSecrets[1].name=other-cred"),
    );
    t.check(
        "pull secrets: the template carries the chart's own",
        r.run_pod().has("^  imagePullSecrets:$"),
    );
    t.check("pull secrets: the policy admits only those names, and refuses any other", r.policy().line(r#"    - expression: "!has(object.spec.imagePullSecrets) || object.spec.imagePullSecrets.all(s, s.name in ['regcred', 'other-cred'])""#));
    t.check(
        "pull secrets: ... and says so",
        r.policy()
            .contains("a run pod names no pull secret but the chart's own: regcred and other-cred"),
    );
    let r = t.render(with_run_pods());
    t.check(
        "pull secrets: none set, the template names none",
        r.run_pod().lacks("imagePullSecrets"),
    );
    t.check(
        "policy: ... or envFrom a Secret",
        r.policy().contains("!has(f.secretRef)"),
    );
    t.check("policy (exact): every mount of the work volume has a subPath, in every container and init container", r.policy().line(r#"    - expression: "variables.containers.all(c, !has(c.volumeMounts) || c.volumeMounts.all(m, m.name != 'work' || (has(m.subPath) && m.subPath != '')))""#));
    t.check(
        "policy: ... and the message says a run pod sees its planned directories only",
        r.policy()
            .contains("a run pod mounts the work volume only with a subPath on every mount"),
    );
    t.check(
        "policy: ... or a privileged container or one that may escalate",
        r.policy()
            .contains("c.securityContext.allowPrivilegeEscalation == false"),
    );
    t.check("policy: ... or root", r.policy().contains(") != 0 &&"));
    t.check(
        "policy: ... or hostNetwork, hostPID, hostIPC",
        r.policy().contains("!object.spec.hostNetwork"),
    );
    t.check(
        "policy: ... or a service account token",
        r.policy()
            .contains("object.spec.automountServiceAccountToken == false"),
    );
    t.check(
        "policy: eleven rules (the pull secrets are one)",
        r.policy().count("^    - expression:") == 11,
    );
    t.check(
        "policy: the binding denies",
        r.named("ValidatingAdmissionPolicyBinding", POLICY)
            .has(r#"validationActions: \["Deny"\]"#),
    );
    t.check(
        "policy: ... for this namespace only",
        r.named("ValidatingAdmissionPolicyBinding", POLICY)
            .has("kubernetes.io/metadata.name: coder-ns"),
    );

    // The network policy of the run pods: deny by default (ADR 0042). DNS, the egress proxy's pods on its port, extraEgress, nothing else.
    t.check(
        "netpol: selects the coder's run pods by label",
        r.named("NetworkPolicy", RUN_PODS)
            .has("app.kubernetes.io/managed-by: adam-agent"),
    );
    t.check(
        "netpol: ... of this release",
        r.named("NetworkPolicy", RUN_PODS)
            .has("app.kubernetes.io/instance: coder"),
    );
    t.check(
        "netpol: ... that carry the run label",
        r.named("NetworkPolicy", RUN_PODS)
            .has("key: adam.vymalo.com/run"),
    );
    t.check(
        "netpol: restricts ingress and egress",
        r.named("NetworkPolicy", RUN_PODS).has("^    - Egress$"),
    );
    t.check(
        "netpol: no ingress at all",
        r.named("NetworkPolicy", RUN_PODS).has(r"^  ingress: \[\]$"),
    );
    t.check(
        "netpol: DNS on 53, UDP and TCP",
        r.named("NetworkPolicy", RUN_PODS)
            .count("^          port: 53$")
            == 2,
    );
    t.check(
        "netpol: DNS only to the DNS pods of kube-system",
        r.named("NetworkPolicy", RUN_PODS).has("k8s-app: kube-dns"),
    );
    t.check(
        "netpol: the egress proxy's pods, by their labels ...",
        r.named("NetworkPolicy", RUN_PODS)
            .has("app.kubernetes.io/component: egress-proxy"),
    );
    t.check(
        "netpol: ... on TCP 3128",
        r.named("NetworkPolicy", RUN_PODS)
            .has("^          port: 3128$"),
    );
    t.check(
        "netpol: ... in the policy's own namespace (the only namespaceSelector is DNS's)",
        r.named("NetworkPolicy", RUN_PODS)
            .count("namespaceSelector")
            == 1,
    );
    t.check(
        "netpol: two egress rules and no more: DNS and the proxy",
        r.named("NetworkPolicy", RUN_PODS).count("^    - to:$") == 2,
    );
    t.check(
        "netpol: no rule for the internet: no ipBlock, no 0.0.0.0/0 (deny by default)",
        r.named("NetworkPolicy", RUN_PODS)
            .lacks(r"ipBlock|0\.0\.0\.0/0"),
    );
    t.check(
        "netpol: no rule names an IPv6 range (IPv6 is denied)",
        r.named("NetworkPolicy", RUN_PODS).lacks("cidr: .*:|::"),
    );
    t.check(
        "the coder's own NetworkPolicy still restricts ingress only",
        r.named("NetworkPolicy", "coder").lacks("^    - Egress$"),
    );

    // The egress proxy's own policy (ADR 0042).
    t.check(
        "proxy netpol: selects the proxy's pods, and only them",
        r.named("NetworkPolicy", EGRESS)
            .has("^      app.kubernetes.io/component: egress-proxy$"),
    );
    t.check(
        "proxy netpol: restricts ingress and egress",
        r.named("NetworkPolicy", EGRESS).has("^    - Egress$"),
    );
    t.check(
        "proxy netpol: ingress from the run pods ...",
        r.named("NetworkPolicy", EGRESS)
            .has("app.kubernetes.io/managed-by: adam-agent"),
    );
    t.check(
        "proxy netpol: ... that carry the run label",
        r.named("NetworkPolicy", EGRESS)
            .has("key: adam.vymalo.com/run"),
    );
    t.check(
        "proxy netpol: ... one ingress rule, on TCP 3128",
        r.named("NetworkPolicy", EGRESS).count("^    - from:$") == 1,
    );
    t.check(
        "proxy netpol: ... the port is 3128",
        r.named("NetworkPolicy", EGRESS)
            .has("^          port: 3128$"),
    );
    t.check("proxy netpol: ... from pods only: no ipBlock before the egress, no namespaceSelector but DNS's", r.named("NetworkPolicy", EGRESS).count("namespaceSelector") == 1);
    t.check(
        "proxy netpol: egress to DNS on 53, UDP and TCP",
        r.named("NetworkPolicy", EGRESS)
            .count("^          port: 53$")
            == 2,
    );
    t.check(
        "proxy netpol: ... to the DNS pods of kube-system",
        r.named("NetworkPolicy", EGRESS).has("k8s-app: kube-dns"),
    );
    t.check(
        "proxy netpol: egress to the internet, 0.0.0.0/0 ...",
        r.named("NetworkPolicy", EGRESS).has(r"cidr: 0\.0\.0\.0/0"),
    );
    t.check(
        "proxy netpol: ... except RFC 1918",
        r.named("NetworkPolicy", EGRESS)
            .has("^              - 10.0.0.0/8$"),
    );
    t.check(
        "proxy netpol: ... and link-local (cloud metadata)",
        r.named("NetworkPolicy", EGRESS)
            .has("^              - 169.254.0.0/16$"),
    );
    t.check(
        "proxy netpol: ... on TCP 443 and nothing else",
        egress_ports(&r) == ["443"],
    );
    t.check(
        "proxy netpol: two egress rules and no more: DNS and the internet",
        r.named("NetworkPolicy", EGRESS).count("^    - to:$") == 2,
    );
    t.check(
        "proxy netpol: no rule names an IPv6 range (IPv6 is denied)",
        r.named("NetworkPolicy", EGRESS).lacks("cidr: .*:|::"),
    );

    // Values drive it.
    let r = t.render(
        with_run_pods().set("runPods.networkPolicy.clusterCIDRs={10.42.0.0/16,10.43.0.0/16}"),
    );
    t.check(
        "proxy netpol: the pod and service CIDRs are values-driven: out of the internet rule",
        r.named("NetworkPolicy", EGRESS)
            .has("^              - 10.43.0.0/16$"),
    );
    t.check("proxy: ... and refused by the proxy itself (EGRESS_DENY_CIDRS)", r.doc("Deployment").has(r#"value: "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,100.64.0.0/10,10.42.0.0/16,10.43.0.0/16""#));
    t.check(
        "netpol: the CIDRs open nothing for the run pods",
        r.named("NetworkPolicy", RUN_PODS).lacks("10.43.0.0/16"),
    );
    let vals = "runPods:\n  networkPolicy:\n    blockedCIDRs: []\n    clusterCIDRs: []\n";
    let r = t.render(with_run_pods().values(vals));
    t.check(
        "proxy netpol: no CIDR to leave out: no except list",
        r.named("NetworkPolicy", EGRESS)
            .lacks("^            except:$"),
    );
    t.check(
        "proxy: ... and no EGRESS_DENY_CIDRS (the proxy keeps its built-in ranges)",
        r.doc("Deployment").lacks("EGRESS_DENY_CIDRS"),
    );
    let r = t.render(with_run_pods().set("runPods.egressProxy.ports={443,8443}"));
    t.check(
        "proxy: more ports are values-driven: EGRESS_PORTS",
        r.doc("Deployment").has(r#"value: "443,8443""#),
    );
    t.check(
        "proxy netpol: ... and the ports of the internet rule",
        egress_ports(&r) == ["443", "8443"],
    );
    let r = t.render(
        with_run_pods().set("runPods.networkPolicy.extraEgress[0].to[0].ipBlock.cidr=10.9.9.9/32"),
    );
    t.check(
        "netpol: extra egress rules are appended (a model gateway in the cluster)",
        r.named("NetworkPolicy", RUN_PODS).has("cidr: 10.9.9.9/32"),
    );
    t.check(
        "netpol: ... to the run pods' policy only, not the proxy's",
        r.named("NetworkPolicy", EGRESS).lacks("10.9.9.9"),
    );
    t.check(
        "netpol: ... after DNS and the proxy",
        r.named("NetworkPolicy", RUN_PODS).count("^    - to:$") == 3,
    );
}
