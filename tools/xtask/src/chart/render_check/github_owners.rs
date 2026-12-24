//! `github.app.owners`: the installation of each owner is found (ADR 0017).

use super::*;

const OWNERS_ENV: &str = "name: (GITHUB_APP_ID|GITHUB_APP_OWNERS|GITHUB_APP_PRIVATE_KEY_PATH)$";

/// The values an App with owners needs, with a key file next to the commands accepted, as in `app`.
fn owners() -> Values {
    plain()
        .set("github.auth=app")
        .set("github.app.id=1234567")
        .set("github.app.owners={acme,Other-Org}")
        .set("github.app.privateKeySecret=coder-github-app")
        .set("runPods.allowCommandsNextToSecrets=true")
}

pub fn run(t: &mut Sheet) {
    // github.app.owners: no pin, the installation of each owner is found (ADR 0017). Exactly one of the pin and the
    // owners; the owners are what the coder may act for, and there is no default.
    let r = t.render(owners());
    t.check(
        "owners: the pod gets the App's ID, the owners and the key path",
        r.count(OWNERS_ENV) == 3,
    );
    t.check(
        "owners: no GITHUB_APP_INSTALLATION_ID, there is no pin",
        r.lacks("GITHUB_APP_INSTALLATION_ID"),
    );
    t.check(
        "owners: GITHUB_APP_OWNERS is the list, comma-joined, as written",
        r.sts().has(r#"^              value: "acme,Other-Org"$"#),
    );
    t.check(
        "owners: exactly one GITHUB_APP_OWNERS",
        r.count("name: GITHUB_APP_OWNERS$") == 1,
    );
    t.check(
        "owners: no GITHUB_TOKEN, the key is a file from the named Secret, read-only",
        r.sts().has("^            secretName: coder-github-app$"),
    );
    t.check(
        "owners: the key is mounted into the coder's container only (not the sidecar)",
        r.coder().has("mountPath: /var/run/secrets/github-app"),
    );
    t.check(
        "owners: the GitHub MCP sidecar still holds nothing",
        r.sidecars()
            .lacks("github-app|secretName|GITHUB_APP|volumeMounts"),
    );
    t.check(
        "owners: no Secret object and no key in the render",
        r.lacks("^kind: Secret$|PRIVATE KEY"),
    );
    t.check(
        "owners: the model, workspace and check settings are unchanged",
        r.sts().count(WORKSPACE_AND_CHECKS) == 10,
    );
    t.check(
        "owners: still never exposed",
        r.lacks("^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)"),
    );
    // A pin renders as before, and the owners value is empty by default.
    let r = t.render(app());
    t.check(
        "a pin: GITHUB_APP_INSTALLATION_ID and no GITHUB_APP_OWNERS",
        r.lacks("GITHUB_APP_OWNERS"),
    );
    t.check(
        "a pin: it is rendered once",
        r.count("name: GITHUB_APP_INSTALLATION_ID$") == 1,
    );
    // The forms the owners come in.
    let vals = r#"github:
  auth: app
  app:
    id: 1234567
    privateKeySecret: coder-github-app
    owners: "acme, Other-Org  third,"
runPods:
  allowCommandsNextToSecrets: true
"#;
    let r = t.render(plain().values(vals));
    t.check(
        "owners: a string of names separated by commas or spaces is accepted",
        r.sts()
            .has(r#"^              value: "acme,Other-Org,third"$"#),
    );
    let vals = r#"github:
  auth: app
  app:
    id: 1234567
    privateKeySecret: coder-github-app
    owners: ["  acme ", "", 42]
runPods:
  allowCommandsNextToSecrets: true
"#;
    let r = t.render(plain().values(vals));
    t.check(
        "owners: entries are trimmed, blanks dropped, a number is its digits",
        r.sts().has(r#"^              value: "acme,42"$"#),
    );
    let r = t.render(owners().set("github.app.owners={*}"));
    t.check(
        "owners: * is passed through (the binary warns, and refuses it beside names)",
        r.sts().has(r#"^              value: "\*"$"#),
    );
    // Roles: a control plane renders none of it, the split worker has it, the front has not.
    let r = t.render(owners().set("config.role=control-plane"));
    t.check(
        "owners: a control plane gets no App variable and no key volume",
        r.lacks(&format!("{OWNERS_ENV}|github-app")),
    );
    let r = t.render(owners().set("topology=split"));
    t.check(
        "split + owners: the worker gets the owners",
        r.sts().has("name: GITHUB_APP_OWNERS$"),
    );
    t.check(
        "split + owners: the front has no App variable, volume or mount",
        r.raw_doc("Deployment").lacks(&format!(
            "{OWNERS_ENV}|github-app|claimName|mountPath: /work"
        )),
    );
    // Guards.
    let e = t.error(owners().set("github.app.installationId=98765432"));
    t.refused(
        "a pin and owners together fail",
        owners().set("github.app.installationId=98765432"),
    );
    t.check(
        "the error says both are set and names both values",
        e.has("github.app.installationId and github.app.owners are both set"),
    );
    let e = t.error(app().set("github.app.installationId="));
    t.refused(
        "neither the pin nor owners fails",
        app().set("github.app.installationId="),
    );
    t.check(
        "the error names both ways",
        e.has("github.app.installationId.*github.app.owners"),
    );
    t.refused(
        "an empty owners list with no pin fails",
        owners().set("github.app.owners=null"),
    );
    let vals = r#"github:
  auth: app
  app:
    id: 1234567
    privateKeySecret: coder-github-app
    owners: [" ", ""]
runPods:
  allowCommandsNextToSecrets: true
"#;
    t.refused(
        "a blank-only owners list with no pin fails",
        plain().values(vals),
    );
    t.refused(
        "a bad pin is not mistaken for no pin: installationId=abc with owners fails",
        owners().string("github.app.installationId=abc"),
    );
    t.renders(
        "token mode ignores github.app.owners",
        plain().set("github.app.owners={acme}"),
    );
    let r = t.render(plain().set("github.app.owners={acme}"));
    t.check(
        "token mode renders no GITHUB_APP_OWNERS",
        r.lacks("GITHUB_APP_OWNERS"),
    );
}
