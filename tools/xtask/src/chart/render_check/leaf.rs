//! The process's own leaf (ADR 0109), the private CA of the MCP servers, and the schedules.

use super::*;

fn leaf() -> Values {
    tagged()
        .set("leaf.enabled=true")
        .set("leaf.issuerUrl=http://idp.example.svc:8091")
}

fn mcp_ca() -> Values {
    tagged().set("mcp.caConfigMap.name=cluster-ca")
}

pub fn run(t: &mut Sheet) {
    // The process's own leaf (adam ADR 0109): off by default, so no render above moves. On, the pod projects a token for the
    // issuer into a volume of its own, the settings say `issuer`, readiness follows the leaf, and the token is mounted in the
    // coder container alone. automountServiceAccountToken stays false.
    let r = t.render(tagged());
    t.check(
        "leaf off: no LEAF_ setting, no leaf volume, readiness on /healthz",
        r.lacks("LEAF_|leaf-token|readyz"),
    );
    let r = t.render(leaf());
    t.check(
        "leaf: LEAF_SOURCE is issuer",
        r.setting_is(Worker, "LEAF_SOURCE", "issuer"),
    );
    t.check(
        "leaf: the issuer's address is the value",
        r.setting_is(Worker, "LEAF_ISSUER_URL", "http://idp.example.svc:8091"),
    );
    t.check(
        "leaf: the audience defaults to another-idp",
        r.setting_is(Worker, "LEAF_ISSUER_AUDIENCE", "another-idp"),
    );
    t.check(
        "leaf: the token path is the default of the binary",
        r.setting_is(
            Worker,
            "LEAF_TOKEN_PATH",
            "/var/run/secrets/another/issuer/token",
        ),
    );
    t.check(
        "leaf: no key file and no key variable is rendered",
        r.lacks("LEAF_KEY|LEAF_CHAIN"),
    );
    t.check(
        "leaf: the pod projects a token for the issuer",
        r.raw_doc("StatefulSet")
            .has(r#"^                  audience: "another-idp"$"#),
    );
    t.check(
        "leaf: ... valid for 600 seconds",
        r.raw_doc("StatefulSet")
            .has("^                  expirationSeconds: 600$"),
    );
    t.check("leaf: ... mounted read-only in the directory of the default token path, in the coder container", r.raw_doc("StatefulSet").has("^              mountPath: /var/run/secrets/another/issuer$"));
    t.check(
        "leaf: the readiness probe is /readyz, liveness and startup stay on /healthz",
        r.raw_doc("StatefulSet").count("path: /readyz") == 1
            && r.raw_doc("StatefulSet").count("path: /healthz") == 2,
    );
    t.check(
        "leaf: the pod still does not automount a token",
        r.raw_doc("StatefulSet")
            .has("^      automountServiceAccountToken: false$"),
    );
    t.check(
        "leaf: the pod runs as a ServiceAccount of its own, not default",
        r.raw_doc("StatefulSet")
            .has("^      serviceAccountName: coder$")
            && r.raw_doc("ServiceAccount").has("^  name: coder$"),
    );
    let r = t.render(leaf().set("topology=split"));
    t.check(
        "leaf, split: the front holds one too, with its own ServiceAccount and the readiness route",
        [
            "^      serviceAccountName: coder-front$",
            "path: /readyz",
            "name: leaf-token",
        ]
        .iter()
        .all(|p| r.raw_doc("Deployment").has(p)),
    );
    t.check(
        "leaf, split: LEAF_SOURCE is in the front's settings",
        r.setting_is(Front, "LEAF_SOURCE", "issuer"),
    );
    let r = t.render(leaf().set("runPods.enabled=true"));
    t.check(
        "leaf with run pods: the coder pod keeps the ServiceAccount of the run pods",
        r.raw_doc("StatefulSet")
            .has("^      serviceAccountName: coder$"),
    );
    t.check(
        "leaf with run pods: the leaf token is a volume of its own, beside the API's",
        ["leaf-token", "kube-api-access"]
            .iter()
            .all(|v| r.volume_names().iter().filter(|n| n == v).count() == 1),
    );
    t.refused(
        "leaf: the issuer's address is required",
        tagged().set("leaf.enabled=true"),
    );
    t.refused(
        "leaf: an issuer address that is not http(s) is refused",
        leaf().set("leaf.issuerUrl=idp.example.svc"),
    );
    t.refused(
        "leaf: an empty audience is refused",
        leaf().set("leaf.audience="),
    );
    t.refused(
        "leaf: LEAF_ISSUER_URL in extraEnv is refused",
        leaf().string("config.extraEnv.LEAF_ISSUER_URL=http://x"),
    );
    let r = t.render(leaf().set("config.modelAuth=leaf"));
    t.check(
        "leaf: modelAuth=leaf renders MODEL_AUTH=leaf",
        r.setting_is(Worker, "MODEL_AUTH", "leaf"),
    );
    t.refused(
        "leaf: modelAuth=leaf without the leaf is refused",
        tagged().set("config.modelAuth=leaf"),
    );

    // The private CA of the MCP servers and the thread-tools endpoint (adam MCP_CA_FILE, values mcp.caConfigMap): off by default, so no
    // render above moves. On, a ConfigMap key is mounted read-only in a directory of its own and the setting names the file.
    let r = t.render(tagged());
    t.check(
        "mcp CA off: no MCP_CA_FILE and no mcp-ca volume",
        r.lacks("ca_file|mcp-ca"),
    );
    let r = t.render(mcp_ca());
    t.check(
        "mcp CA: the setting names the mounted file",
        r.setting_is(Worker, "MCP_CA_FILE", "/etc/adam/ca/ca.pem"),
    );
    t.check(
        "mcp CA: the volume is the named ConfigMap",
        r.raw_doc("StatefulSet")
            .has("^            name: cluster-ca$"),
    );
    t.check(
        "mcp CA: ... mounted read-only at /etc/adam/ca",
        r.raw_doc("StatefulSet")
            .has("^              mountPath: /etc/adam/ca$"),
    );
    let r = t.render(mcp_ca().set("mcp.caConfigMap.key=root.pem"));
    t.check(
        "mcp CA: the key is the file's name",
        r.setting_is(Worker, "MCP_CA_FILE", "/etc/adam/ca/root.pem"),
    );
    let r = t.render(mcp_ca().set("topology=split"));
    t.check(
        "mcp CA, split: the front reads it too",
        r.setting_is(Front, "MCP_CA_FILE", "/etc/adam/ca/ca.pem"),
    );
    t.refused(
        "mcp CA: a name that is not a ConfigMap name is refused",
        mcp_ca().set("mcp.caConfigMap.name=Not_A_Name"),
    );
    t.refused(
        "mcp CA: a key with a slash is refused",
        mcp_ca().set("mcp.caConfigMap.key=a/b.pem"),
    );
    t.refused(
        "mcp CA: MCP_CA_FILE in extraEnv beside it is refused",
        mcp_ca().string("config.extraEnv.MCP_CA_FILE=/x"),
    );

    // `schedules/v1` is an opt-in: off by default, so no render above has A2A_SCHEDULES.
    let r = t.render(tagged().set("config.a2aSchedules=true"));
    t.check(
        "a2aSchedules: A2A_SCHEDULES is a setting",
        r.setting_is(Worker, "A2A_SCHEDULES", "true"),
    );
    let r = t.render(tagged().set("config.a2aSchedules=false"));
    t.check(
        "a2aSchedules off: no A2A_SCHEDULES is rendered",
        r.lacks("A2A_SCHEDULES"),
    );
    t.refused(
        "a2aSchedules: a value that is not a boolean is refused",
        tagged().string("config.a2aSchedules=yes"),
    );
}
