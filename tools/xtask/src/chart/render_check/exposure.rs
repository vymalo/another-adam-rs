//! The default render: what is exposed, where the secrets are, and what each role gets.

use super::*;

const SECRETS_OF_WORKERS: &str = "secretKey: (MODEL_API_KEY|GITHUB_TOKEN)$";

pub fn run(t: &mut Sheet) {
    // The checks below read the default render again.
    let r = t.render(tagged());

    // Local-process MCP servers are the coder's alone to allow (ADR 0009, decision 8): the image sets nothing.
    // The shipped mcp.json no longer starts one (the GitHub MCP server is a sidecar, ADR 0017, D4), but the worker
    // keeps the variable for one release, for a vendored agent folder that still does.
    t.check(
        "the worker keeps allowing local-process MCP servers for one release",
        r.count("name: MCP_ALLOW_STDIO") == 1,
    );

    t.check(
        "never exposed: no Ingress, Route or Gateway",
        r.lacks("^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$"),
    );
    t.check(
        "never exposed: no LoadBalancer or NodePort",
        r.lacks("type: (LoadBalancer|NodePort)"),
    );
    t.check(
        "exactly one Service, and it is ClusterIP",
        r.count("^kind: Service$") == 1,
    );
    t.check("the Service is ClusterIP", r.has("^  type: ClusterIP$"));
    t.check("a NetworkPolicy exists", r.has("^kind: NetworkPolicy$"));
    t.check(
        "ingress only from the another-agentic-system namespace",
        r.has("kubernetes.io/metadata.name: another-agentic-system"),
    );
    t.check(
        "the NetworkPolicy restricts ingress only (egress stays open)",
        r.lacks("^    - Egress$"),
    );
    t.check(
        "one StatefulSet with one replica",
        r.count("^kind: StatefulSet$") == 1,
    );
    t.check("one replica", r.has("^  replicas: 1$"));
    t.check(
        "fsGroupChangePolicy is OnRootMismatch",
        r.has("fsGroupChangePolicy: OnRootMismatch"),
    );
    t.check("runs as uid 10001, non-root", r.has("runAsUser: 10001"));
    t.check(
        "the PVC is on longhorn and mounted at /work",
        r.has(r#"storageClassName: "longhorn""#),
    );
    t.check("/work is the workspace root", r.has("mountPath: /work"));
    t.check(
        "terminationGracePeriodSeconds is at least 60",
        r.sts()
            .grep("terminationGracePeriodSeconds:")
            .iter()
            .all(|l| {
                l.split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_some_and(|s| s >= 60)
            })
            && r.sts().has("terminationGracePeriodSeconds:"),
    );
    t.check(
        "liveness, readiness and startup probes use /healthz",
        r.count("path: /healthz") == 3,
    );
    t.check("a CNPG Cluster exists", r.has("^kind: Cluster$"));
    t.check(
        "DATABASE_URL comes from the CNPG app secret",
        r.has("name: coder-db-app"),
    );
    t.check(
        "an ExternalSecret reads from ssegning-aws",
        r.has("name: ssegning-aws"),
    );
    t.check(
        "the ExternalSecret key is prod/meta/test-app",
        r.has("key: prod/meta/test-app"),
    );
    t.check(
        "no Secret object is rendered (no plaintext secrets)",
        r.lacks("^kind: Secret$"),
    );
    t.check(
        "no token-looking value in the render",
        r.lacks("(ghp_|github_pat_|sk-[A-Za-z0-9]{8})"),
    );
    t.check(
        "the image tag comes from values",
        r.has(r#"image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234""#),
    );
    t.check(
        "the coder container runs the coder profile of adam-agent (ADR 0109)",
        r.has("name: ADAM_PROFILE"),
    );
    t.check("... and the profile is coder", r.has(r#"value: "coder""#));
    t.check(
        "ROLE is not rendered by default (the binary runs all)",
        r.lacks("name: ROLE"),
    );
    t.check(
        "the agent card URL is the in-cluster Service",
        r.has("http://coder.coder-ns.svc.cluster.local:8080/"),
    );

    t.check(
        "repositories are restricted to github.com by default",
        r.has("name: ALLOWED_REPO_HOSTS"),
    );
    t.check(
        "the default allowlist is exactly github.com",
        r.has(r#"value: "github.com""#),
    );
    t.check(
        "local repositories are never enabled by the chart",
        r.lacks("ALLOW_LOCAL_REPOS"),
    );
    t.check(
        "the GitHub API is api.github.com by default",
        r.has(r#"value: "https://api.github.com""#),
    );

    // Overrides take effect (values-driven, not hard-coded).
    let r = t.render(
        plain()
            .set("externalSecrets.properties.githubToken=my_prop")
            .set("networkPolicy.allowedNamespace=orchestrator")
            .set("persistence.storageClass=fast"),
    );
    t.check(
        "ExternalSecret property names are values-driven",
        r.has("property: my_prop"),
    );
    t.check(
        "the allowed namespace is values-driven",
        r.has("kubernetes.io/metadata.name: orchestrator"),
    );
    t.check(
        "the storage class is values-driven",
        r.has(r#"storageClassName: "fast""#),
    );

    let r = t.render(
        plain()
            .set("config.allowedRepoHosts={github.com,ghe.example.com:8443}")
            .set("config.githubApiUrl=https://ghe.example.com/api/v3"),
    );
    t.check(
        "the repository allowlist is values-driven and comma-joined",
        r.has(r#"value: "github.com,ghe.example.com:8443""#),
    );
    t.check(
        "the GitHub API URL is values-driven",
        r.has(r#"value: "https://ghe.example.com/api/v3""#),
    );

    t.check(
        "creating repositories is off by default: no CREATE_REPO_OWNERS",
        r.lacks("name: CREATE_REPO_OWNERS"),
    );
    let r = t.render(plain().set("github.createRepoOwners={acme,scratch}"));
    t.check(
        "the owners a repository may be created for are values-driven and comma-joined",
        r.has(r#"value: "acme,scratch""#),
    );
    t.check(
        "CREATE_REPO_OWNERS is rendered once",
        r.count("name: CREATE_REPO_OWNERS") == 1,
    );
    let r = t.render(
        plain()
            .set("config.role=control-plane")
            .set("github.createRepoOwners={acme}"),
    );
    t.check(
        "a control plane gets no CREATE_REPO_OWNERS",
        r.lacks("name: CREATE_REPO_OWNERS"),
    );

    let r = t.render(plain().set("config.role=worker"));
    t.check(
        "ROLE is rendered when config.role is set",
        r.has("name: ROLE"),
    );
    t.check("ROLE carries the value", r.has(r#"value: "worker""#));
    t.check(
        "the probes still use /healthz for a worker",
        r.count("path: /healthz") == 3,
    );

    // The model and GitHub settings belong to the roles that run workers. A control plane only starts,
    // delivers to, cancels and views runs, so it gets none of them (and needs neither secret).

    let r = t.render(plain().set("config.role=control-plane"));
    t.check(
        "a control plane renders ROLE=control-plane",
        r.has(r#"value: "control-plane""#),
    );
    t.check(
        "a control plane gets no model or GitHub settings",
        r.lacks(MODEL_AND_GITHUB),
    );
    t.check(
        "a control plane gets no workspace or check settings",
        r.lacks(WORKSPACE_AND_CHECKS),
    );
    t.check(
        "a control plane connects no MCP server, so it allows none: no MCP_ALLOW_STDIO",
        r.lacks("name: MCP_ALLOW_STDIO"),
    );
    t.check(
        "a control plane's ExternalSecret carries neither worker secret",
        r.lacks(SECRETS_OF_WORKERS),
    );
    t.check(
        "a control plane keeps the A2A tokens, the database and the public URL",
        r.count(FRONT_ENV) == 3,
    );
    t.check(
        "a control plane's ExternalSecret still has the A2A tokens",
        r.has("secretKey: A2A_BEARER_TOKENS"),
    );
    t.check(
        "a control plane still mounts /work (the volume claim is unchanged)",
        r.has("mountPath: /work"),
    );
    t.check(
        "the probes still use /healthz for a control plane",
        r.count("path: /healthz") == 3,
    );
    let r = t.render(
        plain()
            .set("config.role=control-plane")
            .set("externalSecrets.properties.modelApiKey=null")
            .set("externalSecrets.properties.githubToken=null"),
    );
    t.check(
        "a control plane renders without the two worker secret properties",
        r.lacks(SECRETS_OF_WORKERS),
    );
    // The binary trims and case-folds ROLE, so the chart must too.
    let r = t.render(
        plain()
            .string("config.role= Control-Plane ")
            .set("externalSecrets.properties.modelApiKey=null")
            .set("externalSecrets.properties.githubToken=null"),
    );
    t.check(
        "a padded, mixed-case control-plane role is a control plane too",
        r.lacks(MODEL_AND_GITHUB),
    );

    // The roles that run workers keep all of it, and their two secrets are required.
    for role in ["", "all", "worker"] {
        let label = if role.is_empty() { "default" } else { role };
        let r = t.render(plain().role(role));
        t.check(
            &format!("the {label} role gets the model and GitHub settings"),
            r.count(MODEL_AND_GITHUB) == 4,
        );
        t.check(
            &format!("the {label} role gets the workspace and check settings"),
            r.count(WORKSPACE_AND_CHECKS) == 10,
        );
        t.check(
            &format!(
                "the {label} role gets both worker secrets, in the pod and in the ExternalSecret"
            ),
            r.count(SECRETS_OF_WORKERS) == 2,
        );
        t.check(
            &format!("the {label} role reads both worker secrets from the Secret"),
            r.count("^                  key: (MODEL_API_KEY|GITHUB_TOKEN)$") == 2,
        );
        for property in ["modelApiKey", "githubToken"] {
            t.refused(
                &format!(
                    "the {label} role fails to render without externalSecrets.properties.{property}"
                ),
                plain()
                    .role(role)
                    .set(&format!("externalSecrets.properties.{property}=null")),
            );
        }
    }
}
