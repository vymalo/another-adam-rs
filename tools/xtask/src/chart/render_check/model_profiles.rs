//! The profiles per model (`config.modelProfiles`, ADR 0063 and ADR 0064).

use super::*;

const PROFILES_MAP: &str = r#"{"presets":{"quick":{"reasoningEffort":"low"}},"profiles":{"coder":{"preset":"quick","reasoningEfforts":["low","medium","high","max"],"reasoningWire":"reasoning_effort","maxOutputTokensLimit":131072},"small-chat":{"reasoningEfforts":[],"maxOutputTokensLimit":65536,"extraBody":{"enable_thinking":false}}}}"#;

pub fn run(t: &mut Sheet) {
    let r = t.render(plain());
    // The per-model profiles (values `config.modelProfiles`, ADR 0063 and ADR 0064): ONE JSON file the workers
    // read at startup (MODEL_ALIASES_FILE). Unset (an empty map) renders nothing, so the golden above is byte for
    // byte the same. JSON only for now: the chart renders the map as JSON and the binary refuses a bad file (exit 78),
    // so a value that is not a map never reaches the pod.
    t.check(
        "profiles off: no ConfigMap, no MODEL_ALIASES_FILE, no checksum",
        r.lacks("model-profiles|MODEL_ALIASES_FILE|checksum/model-profiles"),
    );
    let r = t.render(tagged().json(&format!("config.modelProfiles={PROFILES_MAP}")));
    t.check(
        "profiles: the settings and the profiles file, two ConfigMaps",
        r.count("^kind: ConfigMap$") == 2,
    );
    t.check("profiles: it parses as JSON", r.profiles().is_object());
    t.check(
        "profiles: the presets and the models are the values",
        keys(&r.profiles()["presets"]) == ["quick"]
            && keys(&r.profiles()["profiles"]) == ["coder", "small-chat"],
    );
    t.check(
        "profiles: a preset's effort and a profile's wire are kept",
        r.profiles()["presets"]["quick"]["reasoningEffort"] == "low"
            && r.profiles()["profiles"]["coder"]["reasoningWire"] == "reasoning_effort",
    );
    t.check(
        "profiles: the empty list (a model that takes no level) is kept",
        r.profiles()["profiles"]["small-chat"]["reasoningEfforts"] == json!([]),
    );
    t.check(
        "profiles: the extra body is the model's",
        r.profiles()["profiles"]["small-chat"]["extraBody"] == json!({"enable_thinking": false}),
    );
    t.check(
        "profiles: MODEL_ALIASES_FILE is the mounted file",
        r.sts()
            .has(r#"^              value: "/etc/adam/model-profiles.json"$"#),
    );
    t.check(
        "profiles: ... the ConfigMap is mounted read-only there",
        r.sts().has("mountPath: /etc/adam/model-profiles.json$"),
    );
    t.check(
        "profiles: ... the single key by subPath (a changed map rolls the pods)",
        r.sts().has("subPath: model-profiles.json$"),
    );
    t.check(
        "profiles: ... as a volume of the ConfigMap",
        r.sts().has("name: coder-model-profiles$"),
    );
    t.check(
        "profiles: the pod restarts when the file changes: checksum/model-profiles",
        r.sts().has("checksum/model-profiles: "),
    );
    t.check(
        "profiles: no key is in the file (a model profile holds none)",
        r.lacks("Bearer [A-Za-z0-9]"),
    );
    let first = r.sts().after("checksum/model-profiles", 0);
    let r = t.render(
        tagged()
            .json(r#"config.modelProfiles={"profiles":{"coder":{"maxOutputTokensLimit":65536}}}"#),
    );
    t.check(
        "profiles: a changed map changes the checksum",
        first.as_str() != r.sts().after("checksum/model-profiles", 0).as_str(),
    );

    // Roles: only a worker calls a model, so only a worker gets the file.
    let r = t.render(
        tagged()
            .json(&format!("config.modelProfiles={PROFILES_MAP}"))
            .set("topology=split"),
    );
    t.check(
        "profiles split: the worker mounts the file and is told where it is",
        r.sts().has("name: MODEL_ALIASES_FILE$"),
    );
    t.check(
        "profiles split: the front has no file",
        r.doc("Deployment")
            .lacks("model-profiles|MODEL_ALIASES_FILE|checksum/model-profiles"),
    );
    let r = t.render(
        tagged()
            .json(&format!("config.modelProfiles={PROFILES_MAP}"))
            .set("config.role=control-plane"),
    );
    t.check(
        "profiles control plane: no ConfigMap, no file",
        r.lacks("model-profiles|MODEL_ALIASES_FILE"),
    );

    // Guards: the value and its two sections are maps, and MODEL_ALIASES_FILE is the chart's when it mounts the file.
    t.refused(
        "profiles: a value that is not a map fails to render",
        tagged().json(r#"config.modelProfiles="hello""#),
    );
    t.refused(
        "profiles: profiles that is not a map fails to render",
        tagged().json(r#"config.modelProfiles={"profiles":[]}"#),
    );
    t.refused(
        "profiles: presets that is not a map fails to render",
        tagged().json(r#"config.modelProfiles={"presets":"quick"}"#),
    );
    t.refused(
        "profiles set with config.extraEnv.MODEL_ALIASES_FILE fails (the chart sets it)",
        tagged()
            .json(r#"config.modelProfiles={"profiles":{"m":{}}}"#)
            .string("config.extraEnv.MODEL_ALIASES_FILE=/x"),
    );
    t.renders(
        "profiles unset with config.extraEnv.MODEL_ALIASES_FILE is the deployment's own business",
        tagged().string("config.extraEnv.MODEL_ALIASES_FILE=/x"),
    );
}
