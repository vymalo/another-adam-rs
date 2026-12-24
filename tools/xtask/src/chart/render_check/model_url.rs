//! `config.modelBaseUrlFromSecret`: the URL of the model gateway, from the ExternalSecret.

use super::*;

const PLACEHOLDER: &str = "https://gateway.example.invalid/v1";

pub fn run(t: &mut Sheet) {
    // config.modelBaseUrlFromSecret: the model gateway's URL (MODEL_BASE_URL) from the ExternalSecret instead of
    // config.modelBaseUrl, so a deployment keeps it out of git (the owner's decision of 2026-10-04). Off by default,
    // byte-for-byte invisible when off (the golden above). Like MODEL_API_KEY it belongs to the roles that run workers.

    let r = t.render(plain());
    t.check(
        "url off: MODEL_BASE_URL is the literal config.modelBaseUrl",
        r.model_url()
            .has(&format!(r#"^              value: "{PLACEHOLDER}"$"#)),
    );
    t.check(
        "url off: no secretKeyRef for MODEL_BASE_URL",
        r.model_url().lacks("secretKeyRef|valueFrom"),
    );
    t.check(
        "url off: the ExternalSecret copies no MODEL_BASE_URL",
        r.doc("ExternalSecret")
            .lacks("MODEL_BASE_URL|model_base_url"),
    );
    let r = t.render(plain().set("config.modelBaseUrl=https://gw.example.com/v1"));
    t.check(
        "url off: config.modelBaseUrl is values-driven",
        r.model_url()
            .has(r#"^              value: "https://gw.example.com/v1"$"#),
    );
    let r = t.render(
        plain()
            .set("config.modelBaseUrlFromSecret=false")
            .set("externalSecrets.properties.modelBaseUrl=null"),
    );
    t.check(
        "url off: the property name is not read (null is fine)",
        r.doc("ExternalSecret")
            .lacks("model_base_url|MODEL_BASE_URL"),
    );

    for role in ["", "all", "worker"] {
        let label = if role.is_empty() { "default" } else { role };
        let r = t.render(plain().set("config.modelBaseUrlFromSecret=true").role(role));
        t.check(
            &format!("url on, {label} role: MODEL_BASE_URL is read from the Secret"),
            r.model_url().has("^                  key: MODEL_BASE_URL$"),
        );
        t.check(
            &format!("url on, {label} role: from the chart's Secret (named like MODEL_API_KEY's)"),
            r.model_url().count("^ +name: coder$") == 1,
        );
        t.check(
            &format!("url on, {label} role: no literal value for MODEL_BASE_URL"),
            r.model_url().lacks("^              value:"),
        );
        t.check(
            &format!("url on, {label} role: the placeholder is rendered nowhere"),
            r.lacks("gateway.example.invalid"),
        );
        t.check(
            &format!("url on, {label} role: MODEL_BASE_URL is set exactly once"),
            r.count("name: MODEL_BASE_URL$") == 1,
        );
        t.check(
            &format!(
                "url on, {label} role: the ExternalSecret copies the property into MODEL_BASE_URL"
            ),
            r.doc("ExternalSecret")
                .has("^    - secretKey: MODEL_BASE_URL$"),
        );
        t.check(
            &format!("url on, {label} role: the default AWS property is model_base_url"),
            r.doc("ExternalSecret")
                .has("^        property: model_base_url$"),
        );
        t.check(
            &format!("url on, {label} role: model and GitHub settings unchanged in number"),
            r.count(MODEL_AND_GITHUB) == 4,
        );
        t.check(&format!("url on, {label} role: the ExternalSecret has one more key (MODEL_API_KEY, MODEL_BASE_URL, GITHUB_TOKEN, A2A_BEARER_TOKENS)"), r.doc("ExternalSecret").count("secretKey:") == 4);
    }

    let r = t.render(
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("externalSecrets.properties.modelBaseUrl=gateway_url")
            .set("externalSecrets.key=prod/another-agentic/env"),
    );
    t.check(
        "url on: the AWS property is values-driven",
        r.doc("ExternalSecret")
            .has("^        property: gateway_url$"),
    );
    t.check(
        "url on: it is read under externalSecrets.key",
        r.doc("ExternalSecret")
            .has("^        key: prod/another-agentic/env$"),
    );
    t.check(
        "url on: no model_base_url when the property is renamed",
        r.doc("ExternalSecret").lacks("property: model_base_url"),
    );

    // What counts as unset: the placeholder (the default) and an empty value, not a URL.
    t.renders(
        "url on: the default placeholder counts as unset",
        plain().set("config.modelBaseUrlFromSecret=true"),
    );
    t.renders(
        "url on: an explicit placeholder counts as unset",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set(&format!("config.modelBaseUrl={PLACEHOLDER}")),
    );
    t.renders(
        "url on: an empty config.modelBaseUrl counts as unset",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .string("config.modelBaseUrl="),
    );
    t.renders(
        "url on: a null config.modelBaseUrl counts as unset",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("config.modelBaseUrl=null"),
    );
    let r = t.render(
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .string("config.modelBaseUrl="),
    );
    t.check(
        "url on with an empty config.modelBaseUrl: still from the Secret, nothing literal",
        r.model_url().has("^                  key: MODEL_BASE_URL$"),
    );

    // The URL itself is never in the render, whatever the option (a secret property is read at runtime).
    let r = t.render(
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("topology=split")
            .set("front.replicas=2"),
    );
    t.check(
        "url on, split: the worker reads MODEL_BASE_URL from the Secret",
        r.model_url().has("^                  key: MODEL_BASE_URL$"),
    );
    t.check(
        "url on, split: the front has no MODEL_BASE_URL",
        r.doc("Deployment").lacks("MODEL_BASE_URL|model_base_url"),
    );
    t.check(
        "url on, split: the ExternalSecret copies it for the worker",
        r.doc("ExternalSecret")
            .has("^    - secretKey: MODEL_BASE_URL$"),
    );
    t.check(
        "url on, split: the worker still has the four model and GitHub settings",
        r.sts().count(MODEL_AND_GITHUB) == 4,
    );

    // A control plane never reads the model: nothing is rendered, and nothing is required, even with the option on.
    let r = t.render(
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("config.role=control-plane")
            .set("externalSecrets.properties.modelApiKey=null")
            .set("externalSecrets.properties.githubToken=null")
            .set("externalSecrets.properties.modelBaseUrl=null"),
    );
    t.check(
        "url on, control plane: no MODEL_BASE_URL in the pod",
        r.lacks("MODEL_BASE_URL"),
    );
    t.check(
        "url on, control plane: none in the ExternalSecret, no property read",
        r.lacks("model_base_url|secretKey: MODEL_BASE_URL"),
    );
    t.renders("url on, control plane: a control plane with the option and a real URL renders (it reads neither)", plain().set("config.modelBaseUrlFromSecret=true").set("config.role=control-plane").set("config.modelBaseUrl=https://gw.example.com/v1").set("externalSecrets.properties.modelApiKey=null").set("externalSecrets.properties.githubToken=null"));

    // Guards.
    let e = t.error(
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("config.modelBaseUrl=https://gw.example.com/v1"),
    );
    t.refused("url on with a real config.modelBaseUrl fails (a URL in values is written in git and ignored)", plain().set("config.modelBaseUrlFromSecret=true").set("config.modelBaseUrl=https://gw.example.com/v1"));
    t.check(
        "... the error names both values and says what counts as unset",
        e.has("config.modelBaseUrl.*placeholder"),
    );
    t.check("... and never prints the URL", e.lacks("gw.example.com"));
    t.refused(
        "url on with a whitespace-padded real URL fails",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .string("config.modelBaseUrl= https://gw.example.com/v1 "),
    );
    t.refused(
        "url on with a real config.modelBaseUrl fails in split too",
        plain()
            .set("topology=split")
            .set("config.modelBaseUrlFromSecret=true")
            .set("config.modelBaseUrl=https://gw.example.com/v1"),
    );
    let e = t.error(
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("externalSecrets.properties.modelBaseUrl=null"),
    );
    t.refused(
        "url on with no AWS property name fails",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("externalSecrets.properties.modelBaseUrl=null"),
    );
    t.check(
        "... the error names externalSecrets.properties.modelBaseUrl",
        e.has("externalSecrets.properties.modelBaseUrl"),
    );
    t.refused(
        "url on with an empty AWS property name fails",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .string("externalSecrets.properties.modelBaseUrl="),
    );
    let e = t.error(
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("externalSecrets.enabled=false"),
    );
    t.refused(
        "url on with externalSecrets.enabled=false fails",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .set("externalSecrets.enabled=false"),
    );
    t.check(
        "... the error names externalSecrets.enabled",
        e.has("externalSecrets.enabled"),
    );
    t.refused(
        "url on with MODEL_BASE_URL in config.extraEnv fails (the chart sets it)",
        plain()
            .set("config.modelBaseUrlFromSecret=true")
            .string("config.extraEnv.MODEL_BASE_URL=https://gw.example.com/v1"),
    );
    t.renders("url off with MODEL_BASE_URL in config.extraEnv is unchanged (the deployment's own business)", plain().string("config.extraEnv.MODEL_BASE_URL=https://gw.example.com/v1"));
    t.refused(
        "url on as a string fails (a bool is a bool)",
        plain().string("config.modelBaseUrlFromSecret=false"),
    );
    t.refused(
        "url on as a word fails",
        plain().string("config.modelBaseUrlFromSecret=yes"),
    );
    t.renders(
        "url off needs neither the ExternalSecret property nor the option's other values",
        plain()
            .set("externalSecrets.properties.modelBaseUrl=null")
            .set("config.modelBaseUrl=https://gw.example.com/v1"),
    );
}
