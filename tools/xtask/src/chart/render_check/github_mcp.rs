//! The GitHub MCP server, a sidecar of every pod that runs workers (ADR 0017).

use super::*;

pub fn run(t: &mut Sheet) {
    // The GitHub MCP server: a native sidecar (an init container with restartPolicy Always) of every pod that
    // runs workers, in http mode with no credential at all (ADR 0017, D4). The coder sends the token of each call.
    // sidecar [file]: the init containers of the StatefulSet (just the sidecar), from the render or a file.

    let r = t.render(plain());
    t.check(
        "the pod has one init container, the GitHub MCP server",
        r.count("^        - name: github-mcp$") == 1,
    );
    t.check(
        "it is a native sidecar: restartPolicy Always",
        r.sidecars().has("^          restartPolicy: Always$"),
    );
    t.check(
        "it is the coder's own image",
        r.sidecars()
            .has(r#"^          image: "ghcr.io/vymalo/another-adam-rs/coder:sha-[0-9a-zA-Z]+"$"#),
    );
    t.check(
        "it runs github-mcp-server in http mode",
        r.sidecars()
            .has(r#"^          command: \["tini", "--", "github-mcp-server"\]$"#),
    );
    t.check(
        "it is read-only",
        r.sidecars().has("^            - --read-only$"),
    );
    t.check(
        "it has the four toolsets the coder's tools allow-list assumes",
        r.sidecars()
            .has("^            - context,repos,issues,pull_requests$"),
    );
    t.check(
        "it listens on loopback only: --listen-host 127.0.0.1",
        r.sidecars().has("^            - 127.0.0.1$"),
    );
    t.check(
        "it listens on 8082",
        r.sidecars().has(r#"^            - "8082"$"#),
    );
    t.check(
        "it is probed on its port before the coder starts: a startupProbe",
        r.sidecars().has("startupProbe:"),
    );
    t.check("the probe connects to 8082 on loopback from inside the container (the server listens there only)", r.sidecars().has(r#"^              command: \["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8082"\]$"#));
    t.check("the probe is not a kubelet TCP probe: that one connects to the pod IP, which the server does not listen on", r.sidecars().lacks("tcpSocket:"));
    t.check("it holds no credential: no env, Secret, volume, token or key", r.sidecars().lacks("env:|secretKeyRef|secretName|volumeMounts|GITHUB_TOKEN|GITHUB_APP|MODEL_API_KEY|PRIVATE KEY|name: GITHUB_HOST"));
    t.check(
        "it has the container security context",
        r.sidecars().has("allowPrivilegeEscalation: false"),
    );
    t.check(
        "it has resources",
        r.sidecars().has("^          resources:$"),
    );
    t.check(
        "the coder is told where it is: GITHUB_MCP_URL, once",
        r.count("name: GITHUB_MCP_URL$") == 1,
    );
    t.check(
        "GITHUB_MCP_URL is on loopback at the port",
        r.coder()
            .has(r#"^              value: "http://127.0.0.1:8082"$"#),
    );
    t.check(
        "the coder still has the GitHub settings it had",
        r.count(MODEL_AND_GITHUB) == 4,
    );
    t.check(
        "the sidecar adds no health probe path (the coder's three are the only httpGet ones)",
        r.count("path: /healthz") == 3,
    );

    // Values-driven: the port (and the coder's URL with it), the host (only the sidecar has it), off.
    let r = t.render(
        plain()
            .set("githubMcp.port=9100")
            .set("githubMcp.host=ghe.example.com"),
    );
    t.check(
        "the port is values-driven in the arguments",
        r.sidecars().has(r#"^            - "9100"$"#),
    );
    t.check(
        "the port is values-driven in the probe",
        r.sidecars().has(r#"/dev/tcp/127.0.0.1/9100"\]$"#),
    );
    t.check(
        "GITHUB_MCP_URL follows the port",
        r.coder()
            .has(r#"^              value: "http://127.0.0.1:9100"$"#),
    );
    t.check(
        "the host is the sidecar's GITHUB_HOST",
        r.sidecars().has("name: GITHUB_HOST"),
    );
    t.check(
        "GITHUB_HOST carries the host",
        r.sidecars()
            .has(r#"^              value: "ghe.example.com"$"#),
    );
    t.check(
        "the coder's container has no GITHUB_HOST",
        r.coder().lacks("GITHUB_HOST"),
    );
    let r = t.render(plain().set("githubMcp.enabled=false"));
    t.check(
        "githubMcp.enabled=false renders no sidecar and no GITHUB_MCP_URL",
        r.lacks("initContainers:|name: github-mcp$|GITHUB_MCP_URL|restartPolicy: Always"),
    );
    t.refused(
        "an invalid githubMcp.port fails to render",
        plain().set("githubMcp.port=70000"),
    );
    t.refused("port 0 fails to render", plain().set("githubMcp.port=0"));
    t.refused(
        "a port that is no number fails to render",
        plain().string("githubMcp.port=http"),
    );

    // Only the roles that run workers connect an MCP server: a control plane, and the split front, have none.
    let r = t.render(plain().set("config.role=control-plane"));
    t.check(
        "a control plane renders no sidecar and no GITHUB_MCP_URL",
        r.lacks("initContainers:|name: github-mcp$|GITHUB_MCP_URL"),
    );
    for role in ["all", "worker"] {
        let r = t.render(plain().set(&format!("config.role={role}")));
        t.check(
            &format!("the {role} role runs the sidecar"),
            r.count("^        - name: github-mcp$") == 1,
        );
    }
    let r = t.render(plain().set("topology=split"));
    t.check(
        "split: the worker StatefulSet runs the sidecar",
        r.sts().has("^        - name: github-mcp$"),
    );
    t.check(
        "split: the worker is told where it is",
        r.sts().has("name: GITHUB_MCP_URL$"),
    );
    t.check(
        "split: the front Deployment has no sidecar and no GITHUB_MCP_URL",
        r.doc("Deployment")
            .lacks("initContainers:|github-mcp|GITHUB_MCP_URL"),
    );
    t.check(
        "split: the StatefulSet identity still equals the combined one (the PVC is reused)",
        r.keeps_identity(),
    );
    let r = t.render(app());
    t.check(
        "app: the sidecar still holds no key and mounts nothing",
        r.sidecars()
            .lacks("github-app|secretName|volumeMounts|GITHUB_APP|PRIVATE KEY"),
    );
    t.check(
        "app: the key is mounted into the coder's container only",
        r.coder().has("mountPath: /var/run/secrets/github-app"),
    );
    let r = t.render(
        plain()
            .set("workspace.placement=shared")
            .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
            .set("replicaCount=3"),
    );
    t.check(
        "shared: every worker has the sidecar (it is part of the pod)",
        r.count("^        - name: github-mcp$") == 1,
    );
}
