//! An App's key and the commands of a run (ADR 0036, decision 6), and the production values.

use super::*;

const ACCEPT: &str = "ALLOW_COMMANDS_NEXT_TO_SECRETS";

/// An App (a pin, the key a file) with nothing said about where its commands run.
fn key() -> Values {
    plain()
        .set("github.auth=app")
        .set("github.app.id=1234567")
        .set("github.app.installationId=98765432")
        .set("github.app.privateKeySecret=coder-github-app")
}

pub fn run(t: &mut Sheet) {
    // ---------------------------------------------------------------------------------------------------------------
    // App mode and where the commands run (ADR 0036, decision 6; vymalo/another-adam-rs#120). The commands of a run
    // run in the coder's own container unless runPods.enabled, next to the App's key file (the chart always mounts the key
    // as a file), and a command can read it, mint installation tokens and act as the App at any access tier. The coder
    // refuses to start that way (exit 78) unless ALLOW_COMMANDS_NEXT_TO_SECRETS=true, so the chart refuses to render it:
    // a sync that fails keeps the running pods, where a rollout would crash-loop the coder. The chart's variable is
    // runPods.allowCommandsNextToSecrets; the variable is rendered only when it is true.
    // ---------------------------------------------------------------------------------------------------------------

    let r = t.render(tagged());
    t.check(
        &format!("the default render (a token) has no {ACCEPT}"),
        r.lacks(ACCEPT),
    );
    let golden = t.golden("combined");
    t.check("... and the golden has none either", golden.lacks(ACCEPT));

    // The refusal: the default of an App is the deployment the chart used to render and the coder now refuses.
    let e = t.error(key());
    t.refused(
        "an App with run pods off and nothing accepted is refused",
        key(),
    );
    t.check(
        "... the error says the coder refuses to start that way (exit 78)",
        e.has(r"refuses to start that way \(exit 78\)"),
    );
    t.check(
        "... and why: a command can read the key and act as the App at any tier",
        e.has("a command can read the key.*at any access tier"),
    );
    t.check(
        "... and the first way out: runPods.enabled=true",
        e.has("Set runPods.enabled=true"),
    );
    t.check(
        "... and the second: runPods.allowCommandsNextToSecrets=true to accept the risk",
        e.has("runPods.allowCommandsNextToSecrets=true to accept the risk"),
    );
    t.check(
        "... and where the upgrade is written down",
        e.has("Upgrading an App deployment"),
    );
    let e = t.error(
        key()
            .set("github.app.installationId=")
            .set("github.app.owners={acme}"),
    );
    t.check(
        "an App by owners is refused the same way",
        e.has("refuses to start that way"),
    );
    let e = t.error(key().set("topology=split"));
    t.check(
        "split: the worker, which holds the key, is refused too",
        e.has("refuses to start that way"),
    );
    t.refused(
        "an App with run pods off is refused in a shared volume too",
        key()
            .set("workspace.placement=shared")
            .set(&format!("workspace.sharedVolume.storageClass={RWX_CLASS}"))
            .set("replicaCount=2"),
    );
    t.refused(
        "acceptance written as a string is refused: it must be a boolean",
        key().string("runPods.allowCommandsNextToSecrets=true"),
    );
    let e = t.error(key().string("runPods.allowCommandsNextToSecrets=true"));
    t.check(
        "... the error names the value and what it got",
        e.has(r#"runPods.allowCommandsNextToSecrets must be true or false, got "true""#),
    );
    t.refused(
        "acceptance that is not a boolean at all is refused",
        key().set("runPods.allowCommandsNextToSecrets=yes"),
    );

    // The acceptance: the variable is rendered, once, as true; the coder still warns.
    let r = t.render(key().set("runPods.allowCommandsNextToSecrets=true"));
    t.check(
        "an App that accepts the risk renders",
        r.sts().env_is(ACCEPT, "true"),
    );
    t.check(
        "... the variable once",
        r.count(&format!("name: {ACCEPT}$")) == 1,
    );
    t.check(
        "... only in the coder's container",
        r.coder().has(&format!("name: {ACCEPT}$")),
    );
    t.check(
        "... not in the GitHub MCP sidecar",
        r.sidecars().lacks(ACCEPT),
    );
    t.check(
        "... the key is still a file mounted in the coder's container",
        r.coder().has("mountPath: /var/run/secrets/github-app"),
    );
    t.check(
        "... and the commands still run here: no run pods",
        r.lacks("RUN_ENVIRONMENT|RUN_POD_"),
    );
    let r = t.render(
        key()
            .set("topology=split")
            .set("runPods.allowCommandsNextToSecrets=true"),
    );
    t.check(
        "split: the worker gets the variable",
        r.sts().has(&format!("name: {ACCEPT}$")),
    );
    t.check(
        "split: the front, which runs no command, does not",
        r.doc("Deployment").lacks(ACCEPT),
    );
    let r = t.render(plain().set("runPods.allowCommandsNextToSecrets=true"));
    t.check("a token deployment that sets it renders it too: it is the value that decides, not the mode", r.sts().env_is(ACCEPT, "true"));
    let r = t.render(
        plain()
            .set("runPods.allowCommandsNextToSecrets=true")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane runs no command: no variable",
        r.lacks(ACCEPT),
    );
    let r = t.render(plain().set("runPods.allowCommandsNextToSecrets=false"));
    t.check(
        "false renders nothing (the variable is only ever true)",
        r.lacks(ACCEPT),
    );
    t.refused(
        "extraEnv cannot set it: the chart owns the variable",
        key()
            .set("runPods.allowCommandsNextToSecrets=true")
            .string(&format!("config.extraEnv.{ACCEPT}=true")),
    );
    let e = t.error(key().string(&format!("config.extraEnv.{ACCEPT}=true")));
    t.check(
        "... the error says which value to set",
        e.has("set runPods.allowCommandsNextToSecrets instead"),
    );

    // The deployments that need no acceptance: where a command cannot read the key.
    let r = t.render(key().set("runPods.enabled=true"));
    t.check(
        "an App with run pods on renders without the acceptance",
        r.lacks(ACCEPT),
    );
    t.check(
        "... the commands run in run pods: RUN_ENVIRONMENT=kubernetes",
        r.sts().has(r#"value: "kubernetes""#),
    );
    t.check(
        "... the run pod template holds no key, App setting or mount of the key",
        r.run_pod()
            .lacks("github-app|private-key|PRIVATE KEY|GITHUB_APP"),
    );
    t.check(
        "... the key is mounted in the coder's container alone",
        r.coder().has("mountPath: /var/run/secrets/github-app"),
    );
    let r = t.render(key().set("topology=split").set("runPods.enabled=true"));
    t.check(
        "split with run pods: the worker renders without the acceptance",
        r.sts().lacks(ACCEPT),
    );
    let r = t.render(key().set("config.role=control-plane"));
    t.check(
        "a control plane runs no command and holds no key: an App renders without the acceptance",
        r.lacks(&format!("{ACCEPT}|github-app")),
    );
    t.refused(
        "DEVCONTAINER_RUNTIME=podman in extraEnv no longer moves the commands: still refused",
        key().string("config.extraEnv.DEVCONTAINER_RUNTIME=podman"),
    );
    t.refused(
        "a removed DEVCONTAINER_RUNTIME in extraEnv no longer moves the commands: still refused",
        key().string("config.extraEnv.DEVCONTAINER_RUNTIME=off"),
    );
    let r = t.render(
        key()
            .set("runPods.allowCommandsNextToSecrets=true")
            .string("config.extraEnv.DEVCONTAINER_RUNTIME=off"),
    );
    t.check(
        "... the acceptance is the only way out",
        r.sts().env_is(ACCEPT, "true"),
    );
    t.check("... and extraEnv still carries the removed variable (the coder ignores it, with a warning)", r.coder().has("DEVCONTAINER_RUNTIME"));

    // The production values: run pods on, an App by owners, the key a file. They render, and nothing accepts the risk.
    let prod = t.production();
    t.renders("the production values render", plain().values(&prod));
    let r = t.render(plain().values(&prod));
    t.check(
        "production: an App, the key a file (GITHUB_APP_PRIVATE_KEY_PATH)",
        r.sts()
            .has(r#"^              value: "/var/run/secrets/github-app/private-key.pem"$"#),
    );
    t.check(
        "production: the App acts for its owners, no pin",
        r.sts().has("name: GITHUB_APP_OWNERS$"),
    );
    t.check(&format!("production: no {ACCEPT}"), r.lacks(ACCEPT));
    t.check(
        "production: the example does not accept the risk (the value is never true in the file)",
        Text::new(prod.as_str()).lacks(r"^\s*allowCommandsNextToSecrets:\s*true"),
    );
    t.check(
        "production: RUN_ENVIRONMENT=kubernetes, the commands run in a pod of their own",
        r.sts().has(r#"value: "kubernetes""#),
    );
    t.check(
        "production: the run pod template and its admission policy exist",
        r.count("^kind: (ConfigMap|ValidatingAdmissionPolicy|ValidatingAdmissionPolicyBinding)$")
            == 5,
    );
    t.check(
        "production: ... and the egress proxy, the only way out of a run pod: its Deployment ...",
        r.named("Deployment", "coder-egress").has("adam-egress"),
    );
    t.check("production: ... and the policy of the run pods that makes it so (no rule for the internet)", r.named("NetworkPolicy", "coder-run-pods").lacks("ipBlock"));
    t.check(
        "production: the run pod template holds no key, App setting or mount of the key",
        r.run_pod()
            .lacks("github-app|private-key|PRIVATE KEY|GITHUB_APP"),
    );
    t.check(
        "production: the key is mounted once, in the coder's container, read-only",
        r.count("mountPath: /var/run/secrets/github-app$") == 1,
    );
    t.check(
        "production: ... read-only",
        r.sts()
            .after("mountPath: /var/run/secrets/github-app$", 1)
            .has("readOnly: true"),
    );
    t.check(
        "production: the GitHub MCP sidecar holds no key",
        r.sidecars()
            .lacks("github-app|secretName|GITHUB_APP|PRIVATE KEY"),
    );
    t.check(
        "production: the git sandbox is there and holds no key, no Secret and no token",
        r.sandbox().has("^          restartPolicy: Always$"),
    );
    t.check(
        "production: ... the key is not in it",
        r.sandbox().lacks(
            "github-app|secretName|secretKeyRef|GITHUB_APP|PRIVATE KEY|private-key|kube-api-access",
        ),
    );
    t.check(
        "production: ... and the App's key is mounted in the coder alone",
        r.coder().names_under("volumeMounts")
            == [
                "work",
                "config",
                "github-app",
                "run-pod",
                "kube-api-access",
                "git-sandbox",
            ],
    );
    t.check(
        "production: no Secret object and no key in the render",
        r.lacks("^kind: Secret$|PRIVATE KEY"),
    );
    t.check(
        "production: still never exposed",
        r.lacks("^kind: (Ingress|IngressRoute|HTTPRoute|Gateway)$|type: (LoadBalancer|NodePort)"),
    );
    t.check(
        "production: no GITHUB_TOKEN anywhere (an App has none)",
        r.lacks("GITHUB_TOKEN"),
    );
}
