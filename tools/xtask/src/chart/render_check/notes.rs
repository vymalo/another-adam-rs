//! What is gone (OpenCode, ADR 0038), and what NOTES.txt says.

use super::*;

/// A copy of the chart whose NOTES.txt is a manifest: `helm template` prints no notes.
struct Notes(TempDir);

impl Notes {
    fn new() -> Result<Self> {
        let dir = TempDir::new("notes-chart")?;
        let from = root().join(CHART);
        Cmd::new("cp")
            .arg("-R")
            .arg(from.join("."))
            .arg(dir.path())
            .capture()?;
        let templates = dir.path().join("templates");
        std::fs::rename(templates.join("NOTES.txt"), templates.join("notes.yaml"))
            .context("rename NOTES.txt")?;
        Ok(Self(dir))
    }

    /// The notes of those values, with what helm says about them (a manifest that is no YAML is an error).
    fn of(&self, t: &Sheet, values: Values) -> Text {
        t.error(
            values
                .chart(self.0.path())
                .only("templates/notes.yaml")
                .debug(),
        )
    }
}

pub fn run(t: &mut Sheet) {
    // The OpenCode path is gone (ADR 0038): no role sets OPENCODE_MODEL, and a values file that still sets
    // config.opencodeModel changes no manifest (the chart has no values.schema.json, so Helm ignores the value)
    // and gets one line in NOTES.txt.
    for role in ["", "all", "worker", "control-plane"] {
        let label = if role.is_empty() { "default" } else { role };
        let r = t.render(tagged().role(role));
        t.check(
            &format!("no role sets OPENCODE_MODEL ({label})"),
            r.lacks("OPENCODE"),
        );
    }
    let r = t.render(tagged().set("topology=split"));
    t.check("no role sets OPENCODE_MODEL (split)", r.lacks("OPENCODE"));
    let r = t.render(with_run_pods());
    t.check(
        "no role sets OPENCODE_MODEL (run pods on)",
        r.lacks("OPENCODE|/opt/adam/bin/opencode"),
    );
    let r = t.render(tagged().set("config.opencodeModel=old-alias"));
    t.check(
        "config.opencodeModel set: the manifests are unchanged (the golden)",
        r.is_golden("combined"),
    );
    // ... whatever else is on: run pods (template, policy, StatefulSet) and the split topology, byte for byte.
    for extra in [
        &["runPods.enabled=true"][..],
        &["topology=split"],
        &["runPods.enabled=true", "topology=split"],
    ] {
        let without = t.render(tagged().sets(extra));
        let extra_text = extra.join(", ");
        let r = t.render(tagged().sets(extra).set("config.opencodeModel=old-alias"));
        t.check(&format!("config.opencodeModel set with ({extra_text}): the render is byte for byte the one without it"), r.raw().as_str() == without.raw().as_str());
    }
    // The run pod template is a deploy when it changes: two different resources give two different checksums.
    let sum = |t: &mut Sheet, memory: &str| {
        t.render(with_run_pods().set(&format!("runPods.resources.limits.memory={memory}")))
            .sts()
            .after("checksum/run-pod:", 0)
            .as_str()
            .to_string()
    };
    let (two, three, again) = (sum(t, "2Gi"), sum(t, "3Gi"), sum(t, "2Gi"));
    t.check(
        "run pods: a changed template changes checksum/run-pod",
        !two.is_empty() && two != three,
    );
    t.check(
        "run pods: ... and the same template keeps it",
        !two.is_empty() && two == again,
    );
    // `helm template` does not print NOTES.txt: a copy of the chart whose NOTES.txt is a manifest does.
    let notes = match Notes::new() {
        Ok(notes) => notes,
        Err(e) => return t.check(&format!("a copy of the chart: {e:#}"), false),
    };
    let e = notes.of(t, tagged().set("config.opencodeModel=old-alias"));
    t.check(
        "config.opencodeModel set: NOTES.txt warns",
        e.has("config.opencodeModel is set and ignored"),
    );
    let e = notes.of(t, tagged());
    t.check(
        "config.opencodeModel unset: NOTES.txt does not warn",
        e.lacks("opencodeModel"),
    );
    let e = notes.of(t, tagged().set("config.modelAuth=injector"));
    t.check(
        "modelAuth=injector: NOTES.txt says the ExternalSecret's model key must be empty",
        e.has("property's value must be EMPTY"),
    );
    t.check(
        "... and names the property",
        e.has("externalSecrets.properties.modelApiKey"),
    );
    t.check(
        "... and says the injector adds the run's credential (ADR 0067)",
        e.has("ADR 0067"),
    );
    t.check(
        "... and warns that the placeholder URL makes every run park",
        e.has("every run would park"),
    );
    t.check("... naming MODEL_PARK_LIMIT", e.has("MODEL_PARK_LIMIT"));
    let e = notes.of(
        t,
        tagged()
            .set("config.modelAuth=injector")
            .set("config.modelBaseUrl=https://injector.example/v1"),
    );
    t.check(
        "modelAuth=injector with a real URL: no placeholder warning",
        e.lacks("every run would park"),
    );
    let e = notes.of(
        t,
        tagged()
            .set("config.modelAuth=injector")
            .set("config.modelBaseUrlFromSecret=true"),
    );
    t.check(
        "modelAuth=injector with the URL from the secret: no placeholder warning",
        e.lacks("every run would park"),
    );
    let e = notes.of(
        t,
        tagged()
            .set("config.modelAuth=device")
            .string("config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example")
            .string("config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder"),
    );
    t.check(
        "modelAuth=device: NOTES.txt has the same empty-key note",
        e.has("property's value must be EMPTY"),
    );
    t.check(
        "... and says device or injector",
        e.has("`device` or `injector`"),
    );
    t.check(
        "... and says the device grant, not the injector",
        e.has("device grant"),
    );
    t.check(
        "... and has no injector placeholder warning",
        e.lacks("every run would park"),
    );
    let e = notes.of(
        t,
        tagged()
            .set("config.modelAuth=injector")
            .set("config.role=control-plane"),
    );
    t.check(
        "modelAuth=injector on a control plane: no empty-key note",
        e.lacks("must be EMPTY"),
    );
    t.check(
        "... and no placeholder warning",
        e.lacks("every run would park"),
    );
    let e = notes.of(t, tagged().set("config.modelAuth=key"));
    t.check(
        "modelAuth=key: NOTES.txt has no empty-key note",
        e.lacks("must be EMPTY"),
    );
    t.check(
        "... and no placeholder warning",
        e.lacks("every run would park"),
    );
    let e = notes.of(
        t,
        tagged()
            .set("config.modelAuth=injector")
            .set("externalSecrets.enabled=false"),
    );
    t.check(
        "modelAuth=injector without the ExternalSecret: no empty-key note",
        e.lacks("must be EMPTY"),
    );
}
