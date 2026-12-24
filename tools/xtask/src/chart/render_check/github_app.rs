//! `github.auth`: a personal access token, or a GitHub App installation (ADR 0009).

use super::*;

const APP_ENV: &str =
    "name: (GITHUB_APP_ID|GITHUB_APP_INSTALLATION_ID|GITHUB_APP_PRIVATE_KEY_PATH)$";

pub fn run(t: &mut Sheet) {
    // github.auth: a personal access token (the default) or a GitHub App installation (ADR 0009).
    // These checks are about the App's wiring, not about where its commands run, so they accept what the chart refuses by
    // default: a key file next to the commands of a run (runPods.allowCommandsNextToSecrets; "App mode and where the
    // commands run" below is what asserts the refusal, the acceptance and the safe deployment).

    let r = t.render(plain());
    t.check(
        "token (default): no GitHub App variable, volume or mount",
        r.lacks(&format!("{APP_ENV}|github-app")),
    );
    t.check(
        "token (default): GITHUB_TOKEN is in the pod, its Secret reference and the ExternalSecret",
        r.count("GITHUB_TOKEN$") == 3,
    );
    let r = t.render(tagged().set("github.auth=token"));
    t.check(
        "github.auth=token renders the golden",
        r.is_golden("combined"),
    );

    let r = t.render(app());
    t.check(
        "app: the pod gets the App's ID, installation and key path",
        r.count(APP_ENV) == 3,
    );
    t.check(
        "app: GITHUB_APP_ID is values-driven",
        r.sts().has(r#"^              value: "1234567"$"#),
    );
    t.check(
        "app: GITHUB_APP_INSTALLATION_ID is values-driven",
        r.sts().has(r#"^              value: "98765432"$"#),
    );
    t.check(
        "app: the key is a file under /var/run/secrets/github-app",
        r.sts()
            .has(r#"^              value: "/var/run/secrets/github-app/private-key.pem"$"#),
    );
    t.check(
        "app: no GITHUB_TOKEN, in the pod or in the ExternalSecret",
        r.lacks("GITHUB_TOKEN"),
    );
    t.check(
        "app: the ExternalSecret keeps the model key and the A2A tokens",
        r.doc("ExternalSecret").count("secretKey:") == 2,
    );
    t.check(
        "app: the key comes from the named Secret, read-only",
        r.sts().has("^            secretName: coder-github-app$"),
    );
    t.check(
        "app: the Secret is mounted read-only, and only the key",
        r.raw_doc("StatefulSet")
            .after("^              mountPath: /var/run/secrets/github-app$", 1)
            .count("^              readOnly: true$")
            == 1,
    );
    t.check(
        "app: the key file is group-readable only",
        r.sts()
            .has("^            defaultMode: 288$|^            defaultMode: 0440$"),
    );
    t.check(
        "app: the per-pod /work volume is untouched",
        r.sts().has("^  volumeClaimTemplates:$"),
    );
    t.check(
        "app: no Secret object and no key in the render",
        r.lacks("^kind: Secret$|PRIVATE KEY"),
    );
    t.check(
        "app: still never exposed",
        r.lacks("^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)"),
    );
    t.check(
        "app: the model, workspace and check settings are unchanged",
        r.sts().count(WORKSPACE_AND_CHECKS) == 10,
    );
    t.check(
        "app: the model settings stay (the token is the only one gone)",
        r.count(MODEL_AND_GITHUB) == 3,
    );
    let r = t.render(app().set("externalSecrets.properties.githubToken=null"));
    t.check(
        "app: externalSecrets.properties.githubToken is not needed",
        r.count(APP_ENV) == 3,
    );

    // A number from a values file is a float64 to Helm: it must not print as 1.234567e+06.
    let vals = r#"github:
  auth: app
  app:
    id: 1234567
    installationId: 98765432
    privateKeySecret: coder-github-app
runPods:
  allowCommandsNextToSecrets: true
"#;
    let r = t.render(plain().values(vals));
    t.check(
        "app: numbers from a values file keep their digits",
        r.has(r#"^              value: "(1234567|98765432)"$"#),
    );
    t.check(
        "app: no number is written in exponent form",
        r.lacks(r#"value: "[0-9.]+e\+[0-9]+""#),
    );
    let r = t.render(app().set("github.app.id=Iv1.abc123"));
    t.check(
        "app: a client ID is used as it is",
        r.sts().has(r#"^              value: "Iv1.abc123"$"#),
    );

    // The roles: a control plane renders no GitHub setting, and needs none of the three values.
    let r = t.render(app().set("config.role=control-plane"));
    t.check(
        "app: a control plane gets no App variable and no key volume",
        r.lacks(&format!("{APP_ENV}|github-app")),
    );
    let r = t.render(
        plain()
            .set("github.auth=app")
            .set("config.role=control-plane"),
    );
    t.check(
        "app: a control plane renders without the three values",
        r.lacks(&format!("{APP_ENV}|github-app")),
    );
    for role in ["all", "worker"] {
        let r = t.render(app().set(&format!("config.role={role}")));
        t.check(
            &format!("app: the {role} role gets the App's variables and the key volume"),
            r.count(APP_ENV) == 3,
        );
    }

    // topology=split: the worker has the key; the front has none of it.
    let r = t.render(app().set("topology=split"));
    t.check(
        "split + app: the worker gets the App's variables",
        r.sts().count(APP_ENV) == 3,
    );
    t.check(
        "split + app: the worker mounts the key Secret",
        r.sts().has("^            secretName: coder-github-app$"),
    );
    t.check(
        "split + app: the front has no App variable, volume or mount",
        r.raw_doc("Deployment")
            .lacks(&format!("{APP_ENV}|github-app|claimName|mountPath: /work")),
    );
    t.check(
        "split + app: the StatefulSet identity equals the combined one (the PVC is reused)",
        r.keeps_identity(),
    );
    t.refused(
        "split + app without the three values fails (the worker needs them)",
        plain().set("topology=split").set("github.auth=app"),
    );

    // A shared volume and the key are two volumes of one pod.
    let r = t.render(
        app()
            .set("workspace.placement=shared")
            .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
            .set("replicaCount=3"),
    );
    t.check(
        "shared + app: the pod mounts the shared claim and the key Secret",
        r.sts().count("^        - name: (work|github-app)$") == 2,
    );
    t.check(
        "shared + app: the claim is still coder-work",
        r.sts().has("^            claimName: coder-work$"),
    );
    t.check(
        "shared + app: still no per-pod volumeClaimTemplates",
        r.sts().lacks("volumeClaimTemplates:"),
    );

    // Guards.
    let e = t.error(plain().set("github.auth=bogus"));
    t.refused(
        "an unknown github.auth fails",
        plain().set("github.auth=bogus"),
    );
    t.check(
        "the unknown-github.auth error says token or app and shows the value",
        e.has(r#"must be token or app.*"bogus""#),
    );
    for missing in ["id", "installationId", "privateKeySecret"] {
        let e = t.error(app().set(&format!("github.app.{missing}=")));
        t.refused(
            &format!("app without github.app.{missing} fails"),
            app().set(&format!("github.app.{missing}=")),
        );
        t.check(
            &format!("app without github.app.{missing}: the error names it"),
            e.has(&format!("github.app.{missing}")),
        );
    }
    for bad in ["0", "-5", "abc", "12x", "1.5"] {
        t.refused(
            &format!("app with installationId={bad} fails"),
            app().string(&format!("github.app.installationId={bad}")),
        );
    }
    t.renders(
        "app with a numeric installationId from --set renders",
        app().set("github.app.installationId=42"),
    );
    t.renders(
        "token mode ignores the github.app values",
        plain()
            .set("github.app.id=")
            .set("github.app.installationId=nope"),
    );
}
