//! The extra MCP servers (`mcp.*`): web search and Context7, off by default.

use super::*;

const SEARCH_URL: &str = "http://search-mcp.coder-ns.svc.cluster.local:8080/mcp";

fn websearch(r: &Render) -> Value {
    r.mcp()["mcpServers"]["websearch"].take()
}

fn context7(r: &Render) -> Value {
    r.mcp()["mcpServers"]["context7"].take()
}

/// The variables a file names as `${VAR}`, once each, sorted.
fn references(file: &Value) -> Vec<String> {
    let text = file.to_string();
    let mut names: Vec<String> = text
        .split("${")
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(name, _)| name.to_string())
        .collect();
    names.sort();
    names.dedup();
    names
}

pub fn run(t: &mut Sheet) {
    // The extra MCP servers (values `mcp.*`): our web search server and Context7, off by default. With either
    // on, the chart renders ONE file of servers (a ConfigMap in the shape of mcp.json) and sets ADAM_EXTRA_MCP_FILE
    // on the workers; the binary merges it over the agent's own mcp.json, so the chart carries no copy of the agent's
    // files. The keys come from the ExternalSecret as env vars that the file names as ${VAR}; never as chart values.
    let r = t.render(plain());
    t.check("off: no ConfigMap, no ADAM_EXTRA_MCP_FILE, no extra key, no MCP_ALLOW_INSECURE, no checksum", r.lacks("ADAM_EXTRA_MCP_FILE|extra-mcp|SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|MCP_ALLOW_INSECURE|checksum/(extra|model|run)"));
    t.check(
        "off: the only ConfigMap is the settings",
        r.count("^kind: ConfigMap$") == 1,
    );
    t.check(
        "the chart ships no copy of the agent's files",
        !root().join(CHART).join("agent").exists(),
    );
    let r = t.render(
        tagged()
            .set("mcp.websearch.url=")
            .set("mcp.context7.enabled=false"),
    );
    t.check(
        "off, set explicitly: the render equals the golden",
        r.is_golden("combined"),
    );
    let r = t.render(tagged().string("mcp.context7.enabled=false"));
    t.check(
        r#"the string "false" is off, not on"#,
        r.is_golden("combined"),
    );

    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .set("mcp.websearch.allowInsecure=true"),
    );
    t.check(
        "websearch: the settings and the servers file, two ConfigMaps",
        r.count("^kind: ConfigMap$") == 2,
    );
    t.check("websearch: it parses as JSON", r.mcp().is_object());
    t.check(
        "websearch: only mcpServers at the top",
        keys(&r.mcp()) == ["mcpServers"],
    );
    t.check(
        "websearch: only websearch (no github: that is the agent's own, nothing is copied)",
        keys(&r.mcp()["mcpServers"]) == ["websearch"],
    );
    t.check(
        "websearch: type http, the URL as set",
        websearch(&r)["type"] == "http" && websearch(&r)["url"] == SEARCH_URL,
    );
    t.check(
        "websearch: the header is Authorization: Bearer ${SEARCH_MCP_TOKEN}",
        websearch(&r)["headers"] == json!({"Authorization": "Bearer ${SEARCH_MCP_TOKEN}"}),
    );
    t.check(
        "websearch: optional by default, no tools allow-list",
        websearch(&r)["optional"] == true && websearch(&r).get("tools").is_none(),
    );
    t.check(
        "websearch: every server entry has only the keys mcp.json knows",
        keys(&websearch(&r))
            .iter()
            .all(|k| ["type", "url", "headers", "tools", "optional"].contains(k)),
    );
    t.check(
        "websearch: server ids are valid (letters, digits, - and _, no __)",
        keys(&r.mcp()["mcpServers"])
            .iter()
            .all(|id| Text::new(*id).has("^[A-Za-z0-9_-]{1,64}$") && !id.contains("__")),
    );
    t.check(
        "websearch: the ExternalSecret copies SEARCH_MCP_TOKEN",
        r.doc("ExternalSecret").has("secretKey: SEARCH_MCP_TOKEN$"),
    );
    t.check(
        "websearch: ... from the property search_mcp_token",
        r.doc("ExternalSecret").has("property: search_mcp_token$"),
    );
    t.check(
        "websearch: ... and nothing for Context7",
        r.doc("ExternalSecret").lacks("CONTEXT7"),
    );
    t.check(
        "websearch: the worker reads SEARCH_MCP_TOKEN as a secretKeyRef, never a value",
        r.sts()
            .after("name: SEARCH_MCP_TOKEN$", 1)
            .has("^ *valueFrom:$"),
    );
    t.check(
        "websearch: ADAM_EXTRA_MCP_FILE is the mounted file",
        r.sts()
            .has(r#"^              value: "/etc/adam/extra-mcp/mcp.json"$"#),
    );
    t.check(
        "websearch: ... the ConfigMap is mounted read-only there",
        r.sts().has("mountPath: /etc/adam/extra-mcp$"),
    );
    t.check(
        "websearch: ... as a volume of the ConfigMap",
        r.sts().has("name: coder-mcp$"),
    );
    t.check(
        "websearch: ADAM_AGENT_DIR is not set: the agent's files stay in the binary",
        r.lacks("ADAM_AGENT_DIR"),
    );
    t.check(
        "websearch: the pod restarts when the file changes: checksum/extra-mcp",
        r.sts().has("checksum/extra-mcp: "),
    );
    t.check(
        "websearch: allowInsecure=true sets MCP_ALLOW_INSECURE, once",
        r.count("name: MCP_ALLOW_INSECURE$") == 1,
    );
    t.check(
        "websearch: no token value anywhere in the render",
        r.lacks("Bearer [A-Za-z0-9]"),
    );
    t.check("websearch: the NetworkPolicy still restricts ingress only (egress to the Service stays open)", r.doc("NetworkPolicy").lacks("^    - Egress$|^  egress:"));
    let first = r.sts().after("checksum/extra-mcp", 0);
    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}2"))
            .set("mcp.websearch.allowInsecure=true"),
    );
    t.check(
        "websearch: a new URL changes the checksum",
        first.as_str() != r.sts().after("checksum/extra-mcp", 0).as_str(),
    );

    let r = t.render(plain().set("mcp.context7.enabled=true"));
    t.check(
        "context7: the servers file has only context7",
        keys(&r.mcp()["mcpServers"]) == ["context7"],
    );
    t.check("context7: the verified endpoint over https, Authorization: Bearer ${CONTEXT7_API_KEY}, optional", context7(&r) == json!({"type": "http", "url": "https://mcp.context7.com/mcp", "headers": {"Authorization": "Bearer ${CONTEXT7_API_KEY}"}, "optional": true}));
    t.check(
        "context7: the ExternalSecret copies CONTEXT7_API_KEY",
        r.doc("ExternalSecret").has("secretKey: CONTEXT7_API_KEY$"),
    );
    t.check(
        "context7: ... from the property context7_api_key",
        r.doc("ExternalSecret").has("property: context7_api_key$"),
    );
    t.check(
        "context7: nothing for websearch, no MCP_ALLOW_INSECURE",
        r.lacks("SEARCH_MCP_TOKEN|MCP_ALLOW_INSECURE"),
    );
    t.check(
        "context7: the worker reads CONTEXT7_API_KEY from the Secret",
        r.sts().has("name: CONTEXT7_API_KEY$"),
    );
    let r = t.render(plain().string("mcp.context7.enabled=true"));
    t.check(
        r#"context7: the string "true" is on"#,
        keys(&r.mcp()["mcpServers"]) == ["context7"],
    );

    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .set("mcp.websearch.allowInsecure=true")
            .set("mcp.context7.enabled=true"),
    );
    t.check(
        "both: the servers are context7 and websearch",
        keys(&r.mcp()["mcpServers"]) == ["context7", "websearch"],
    );
    t.check(
        "both: every ${VAR} of the file is an env var of the worker, from the Secret",
        references(&r.mcp()) == ["CONTEXT7_API_KEY", "SEARCH_MCP_TOKEN"],
    );
    t.check(
        "both: the ExternalSecret has both keys beside the existing ones",
        r.doc("ExternalSecret").count("secretKey:") == 5,
    );

    // A deployment's own values: header name, prefix, tools, https, optional, other property names and AWS secret.
    let r = t.render(
        plain()
            .set("mcp.websearch.url=https://search.example.com/mcp")
            .set("mcp.websearch.header=X-Search-Token")
            .set("mcp.websearch.valuePrefix=")
            .set("mcp.websearch.tools={web_search}")
            .set("mcp.websearch.optional=false")
            .set("mcp.context7.enabled=true")
            .set("mcp.context7.tools={resolve-library-id,query-docs}")
            .set("externalSecrets.properties.searchMcpToken=other_prop")
            .set("externalSecrets.key=prod/another-agentic/env"),
    );
    t.check(
        "values: the header name and an empty prefix",
        websearch(&r)["headers"] == json!({"X-Search-Token": "${SEARCH_MCP_TOKEN}"}),
    );
    t.check(
        "values: tools allow-lists",
        websearch(&r)["tools"] == json!(["web_search"])
            && context7(&r)["tools"] == json!(["resolve-library-id", "query-docs"]),
    );
    t.check(
        "values: optional=false leaves the key out (required is the binary's default)",
        websearch(&r).is_object()
            && websearch(&r).get("optional").is_none()
            && context7(&r)["optional"] == true,
    );
    t.check(
        "values: an https URL needs no MCP_ALLOW_INSECURE",
        r.lacks("MCP_ALLOW_INSECURE"),
    );
    t.check(
        "values: the AWS property is the deployment's",
        r.doc("ExternalSecret").has("property: other_prop$"),
    );
    t.check(
        "values: ... and so is the AWS secret",
        r.doc("ExternalSecret")
            .has("key: prod/another-agentic/env$"),
    );
    for url in [
        "http://localhost:9000/mcp",
        "http://127.0.0.1:9000/mcp",
        "http://search.localhost/mcp",
    ] {
        let r = t.render(plain().set(&format!("mcp.websearch.url={url}")));
        t.check(
            &format!("a loopback http URL ({url}) needs no opt-in and sets no MCP_ALLOW_INSECURE"),
            r.lacks("MCP_ALLOW_INSECURE"),
        );
    }

    // MCP_ALLOW_INSECURE is an explicit opt-in, never automatic: one switch for every server and for the
    // thread-tools endpoints that senders announce.
    t.refused(
        "a plain http URL to another machine fails without the opt-in",
        plain().set(&format!("mcp.websearch.url={SEARCH_URL}")),
    );
    let e = t.error(plain().set(&format!("mcp.websearch.url={SEARCH_URL}")));
    t.check(
        "... and the error names the value and says what the switch covers",
        e.has("mcp.websearch.allowInsecure.*every MCP server"),
    );
    t.renders("the deployment's own config.extraEnv MCP_ALLOW_INSECURE is the opt-in too, and is not duplicated", plain().set(&format!("mcp.websearch.url={SEARCH_URL}")).string("config.extraEnv.MCP_ALLOW_INSECURE=true"));
    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .string("config.extraEnv.MCP_ALLOW_INSECURE=true")
            .set("mcp.websearch.allowInsecure=true"),
    );
    t.check(
        "... one MCP_ALLOW_INSECURE, the deployment's",
        r.count("name: MCP_ALLOW_INSECURE$") == 1,
    );
    t.refused(
        "a plain http Context7 URL needs the opt-in too",
        plain()
            .set("mcp.context7.enabled=true")
            .set("mcp.context7.url=http://ctx.example.com/mcp"),
    );
    t.renders("a plain http Context7 URL with the opt-in sets MCP_ALLOW_INSECURE although websearch is off", plain().set("mcp.context7.enabled=true").set("mcp.context7.url=http://ctx.example.com/mcp").set("mcp.websearch.allowInsecure=true"));
    let r = t.render(
        plain()
            .set("mcp.context7.enabled=true")
            .set("mcp.context7.url=http://ctx.example.com/mcp")
            .set("mcp.websearch.allowInsecure=true"),
    );
    t.check(
        "... once, on the worker",
        r.count("name: MCP_ALLOW_INSECURE$") == 1,
    );
    t.refused(
        r#"extraEnv MCP_ALLOW_INSECURE="false" with a plain http URL fails"#,
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .set("mcp.websearch.allowInsecure=true")
            .string("config.extraEnv.MCP_ALLOW_INSECURE=false"),
    );
    let e = t.error(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .string("config.extraEnv.MCP_ALLOW_INSECURE=false"),
    );
    t.check(
        "... and the error says so",
        e.has(r#"config.extraEnv.MCP_ALLOW_INSECURE is "false""#),
    );
    t.renders(
        r#"extraEnv MCP_ALLOW_INSECURE="false" with an https URL is the deployment's business"#,
        plain()
            .set("mcp.websearch.url=https://search.example.com/mcp")
            .string("config.extraEnv.MCP_ALLOW_INSECURE=false"),
    );
    t.renders(
        "extraEnv MCP_ALLOW_INSECURE=1 counts as the opt-in",
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .string("config.extraEnv.MCP_ALLOW_INSECURE=1"),
    );
    t.renders(
        "allowInsecure with an https URL sets nothing",
        plain()
            .set("mcp.websearch.url=https://search.example.com/mcp")
            .set("mcp.websearch.allowInsecure=true"),
    );
    let r = t.render(
        plain()
            .set("mcp.websearch.url=https://search.example.com/mcp")
            .set("mcp.websearch.allowInsecure=true"),
    );
    t.check("... no MCP_ALLOW_INSECURE", r.lacks("MCP_ALLOW_INSECURE"));
    t.renders(
        "allowInsecure with no server on renders nothing",
        plain().set("mcp.websearch.allowInsecure=true"),
    );
    let r = t.render(plain().set("mcp.websearch.allowInsecure=true"));
    t.check(
        "... and sets no MCP_ALLOW_INSECURE",
        r.lacks("MCP_ALLOW_INSECURE"),
    );

    // Roles: only a worker connects a server, so only a worker gets the file and the keys.
    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .set("mcp.websearch.allowInsecure=true")
            .set("mcp.context7.enabled=true")
            .set("topology=split"),
    );
    t.check(
        "split: the two settings files and one servers file, for the worker",
        r.count("^kind: ConfigMap$") == 3,
    );
    t.check(
        "split: the worker mounts the file and is told where it is",
        r.sts().has("mountPath: /etc/adam/extra-mcp$"),
    );
    t.check(
        "split: ... ADAM_EXTRA_MCP_FILE",
        r.sts().has("name: ADAM_EXTRA_MCP_FILE$"),
    );
    t.check(
        "split: ... and both keys",
        r.sts().has("name: SEARCH_MCP_TOKEN$"),
    );
    t.check(
        "split: ... and CONTEXT7_API_KEY",
        r.sts().has("name: CONTEXT7_API_KEY$"),
    );
    t.check("split: the front has no file, no key, no MCP_ALLOW_INSECURE", r.doc("Deployment").lacks("extra-mcp|EXTRA_MCP|SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|MCP_ALLOW_INSECURE|checksum/extra"));
    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .set("mcp.websearch.allowInsecure=true")
            .set("mcp.context7.enabled=true")
            .set("config.role=control-plane"),
    );
    t.check(
        "control plane: no ConfigMap, no file, no key, no MCP_ALLOW_INSECURE",
        r.lacks("extra-mcp|EXTRA_MCP|SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|MCP_ALLOW_INSECURE"),
    );
    t.check(
        "control plane: the ExternalSecret copies no MCP key",
        r.doc("ExternalSecret")
            .lacks("SEARCH_MCP_TOKEN|CONTEXT7_API_KEY|search_mcp_token|context7_api_key"),
    );
    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .set("mcp.websearch.allowInsecure=true")
            .set("github.auth=app")
            .set("github.app.id=1")
            .set("github.app.installationId=2")
            .set("github.app.privateKeySecret=k")
            .set("runPods.allowCommandsNextToSecrets=true")
            .set("workspace.placement=shared")
            .set("workspace.sharedVolume.storageClass=x")
            .set("replicaCount=2"),
    );
    t.check(
        "with the App key and a shared volume the file is a third volume",
        r.count("^        - name: (extra-mcp|github-app|work)$") == 3,
    );
    let r = t.render(
        plain()
            .set(&format!("mcp.websearch.url={SEARCH_URL}"))
            .set("mcp.websearch.allowInsecure=true")
            .set("githubMcp.port=9100"),
    );
    t.check("the GitHub sidecar and GITHUB_MCP_URL still follow githubMcp.port, the file never names github", r.coder().has(r#"^              value: "http://127.0.0.1:9100"$"#));
    t.check(
        "... the servers file has no github entry",
        r.mcp()["mcpServers"].is_object() && r.mcp()["mcpServers"].get("github").is_none(),
    );

    // Guards.
    for bad in [
        "mcp.websearch.url=ftp://x/mcp",
        "mcp.websearch.url=search.svc/mcp",
        "mcp.websearch.url=http://user:pw@search.svc/mcp",
        "mcp.websearch.url=http://search.svc/mcp?key=$SECRET",
        "mcp.websearch.url=http://${HOST}/mcp",
        "mcp.websearch.header=bad header",
        "mcp.websearch.valuePrefix=${TOKEN}",
        "mcp.websearch.header=",
        "mcp.websearch.tools=web_search",
        "mcp.websearch.optional=yes",
        "mcp.websearch.allowInsecure=maybe",
        "mcp.context7.enabled=perhaps",
    ] {
        t.refused(
            &format!("a bad value fails to render: {bad}"),
            plain()
                .set("mcp.websearch.url=https://search.svc/mcp")
                .string(bad),
        );
    }
    t.refused(
        "tools as a scalar fails (the list is a list)",
        plain()
            .set("mcp.context7.enabled=true")
            .string("mcp.context7.tools=resolve-library-id"),
    );
    t.renders(
        "tools as a list is fine",
        plain()
            .set("mcp.context7.enabled=true")
            .set("mcp.context7.tools={resolve-library-id}"),
    );
    t.refused(
        "context7 with a bad URL fails to render",
        plain()
            .set("mcp.context7.enabled=true")
            .set("mcp.context7.url=ftp://x"),
    );
    t.refused(
        "a server on with externalSecrets.enabled=false fails (a key is never a chart value)",
        plain()
            .set("mcp.context7.enabled=true")
            .set("externalSecrets.enabled=false"),
    );
    t.refused(
        "a server on with its property name empty fails",
        plain()
            .set("mcp.context7.enabled=true")
            .set("externalSecrets.properties.context7ApiKey="),
    );
    t.refused(
        "a server on with config.extraEnv.ADAM_EXTRA_MCP_FILE fails (the chart sets it)",
        plain()
            .set("mcp.context7.enabled=true")
            .string("config.extraEnv.ADAM_EXTRA_MCP_FILE=/x"),
    );
    t.renders(
        "ADAM_AGENT_DIR in extraEnv is the deployment's own business again (unchanged)",
        plain()
            .set("mcp.context7.enabled=true")
            .string("config.extraEnv.ADAM_AGENT_DIR=/x"),
    );
}
