//! The settings are a file (ADR 0099): the ConfigMap, its mount, and what is left in `env`.

use super::*;

/// The secrets of the file, as patterns of its keys.
const SECRETS: &str = r"^(model\.api_key|github\.token|a2a\.bearer_tokens|database\.url|database\.direct_url|memory\.url|memory\.promotion\.token|activity\.bearer_tokens)=";

/// The names under `config.extraEnv` of a values file.
fn extra_env(values: &str) -> Vec<String> {
    values
        .lines()
        .skip_while(|l| !l.starts_with("  extraEnv:"))
        .skip(1)
        .take_while(|l| l.starts_with("    "))
        .filter_map(|l| l.trim_start().split_once(':'))
        .map(|(name, _)| name)
        .filter(|name| name.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
        .map(str::to_string)
        .collect()
}

pub fn run(t: &mut Sheet) {
    // --- The settings are a file (ADR 0099, slice C4) ---------------------------------------------------------------------
    // The chart renders the settings of the coder into an adam.yaml ConfigMap, mounted at /etc/adam/adam.yaml, rolls the
    // pods when it changes, and leaves in `env` the secrets, the per-pod values and config.extraEnv.
    // ADAM_PROFILE is not a setting: it picks the profile of the one binary (ADR 0109), and has no key. It is checked
    // apart below, so the lists of plain variables here stay the settings that stay in the environment.

    // The table of the chart is the schema's: the same variables, the same keys, the same kinds.
    t.check(
        "the chart's key table is the schema's (every variable, key and kind of adam-coder)",
        t.table_is_the_schema(),
    );

    let r = t.render(tagged());
    t.check("default: one ConfigMap holds adam.yaml, named <release>-config, and the StatefulSet mounts it", r.raw_doc("ConfigMap").count(r"^  adam.yaml: \|$") == 1);
    t.check(
        "default: ... the volume is that ConfigMap",
        r.raw_doc("StatefulSet")
            .has("^            name: coder-config$"),
    );
    t.check("default: it is mounted read-only at /etc/adam/adam.yaml, the path the binaries read without being told", r.mounts_adam_yaml("StatefulSet"));
    t.check("default: the file starts with the schema line an editor uses", r.adam_yaml(Worker).lines().next() == Some("# yaml-language-server: $schema=https://raw.githubusercontent.com/vymalo/another-adam-rs/main/docs/reference/adam-coder.config.schema.json"));
    t.check(
        "default: the pod carries checksum/config",
        r.raw_doc("StatefulSet")
            .has("^        checksum/config: [0-9a-f]{64}$"),
    );
    let checksum = r.config_checksums("StatefulSet");
    let again = t.render(tagged());
    let workers = t.render(tagged().set("config.workers=7"));
    let memory = t.render(tagged().set("resources.limits.memory=9Gi"));
    t.check(
        "the checksum is the same for the same values",
        again.config_checksums("StatefulSet") == checksum,
    );
    t.check(
        "a value that is a setting (config.workers) changes checksum/config",
        workers.config_checksums("StatefulSet") != checksum,
    );
    t.check(
        "a value that is no setting (resources) does not",
        memory.config_checksums("StatefulSet") == checksum,
    );
    t.check("default: no non-secret setting is left in env, not even one (ROLE and RUN_POD_INSTANCE are the per-pod ones)", r.only_plain_env("StatefulSet", &["ROLE", "RUN_POD_INSTANCE"]));
    t.check(
        "default: ... and none is, in fact: nothing per pod is rendered",
        r.plain_env("StatefulSet").is_empty(),
    );
    t.check(
        "default: the settings are in the file, typed: a number, a boolean, a list",
        Text::new(r.adam_yaml(Worker))
            .count("^workers: 4$|^  pr_draft: false$|^  allowed_repo_hosts:$")
            == 3,
    );
    t.check("default: the secrets are still secretKeyRefs: the model key, the GitHub token, the A2A tokens, the database", r.raw_doc("StatefulSet").count("^                  key: (MODEL_API_KEY|GITHUB_TOKEN|A2A_BEARER_TOKENS|uri)$") == 4);
    t.check("default: ... and the file names each as a ${VAR} reference, never a value", r.settings(Worker).count(r"^(model\.api_key=\$\{MODEL_API_KEY\}|github\.token=\$\{GITHUB_TOKEN\}|a2a\.bearer_tokens=\$\{A2A_BEARER_TOKENS\}|database\.url=\$\{DATABASE_URL\})$") == 4);
    t.check(
        "default: every key of the file is a key of the schema",
        r.keys_in_schema(Worker),
    );

    // Every topology and role has its file; a pod that reads settings mounts its own.
    let r = t.render(tagged().set("topology=split"));
    t.check(
        "split: two ConfigMaps hold adam.yaml, the worker's and the front's",
        r.raw_doc("ConfigMap").count(r"^  adam.yaml: \|$") == 2,
    );
    t.check("split: the worker mounts coder-config and the front coder-front-config, each read-only at /etc/adam/adam.yaml", r.raw_doc("StatefulSet").has("^            name: coder-config$") && r.raw_doc("Deployment").has("^            name: coder-front-config$") && r.mounts_adam_yaml("Deployment") && r.mounts_adam_yaml("StatefulSet"));
    t.check(
        "split: each pod has one checksum/config, and they differ (the front reads less)",
        r.config_checksums("StatefulSet").len() == 1
            && r.config_checksums("Deployment").len() == 1
            && r.config_checksums("StatefulSet") != r.config_checksums("Deployment"),
    );
    t.check(
        "split: only ROLE stays in the env of the front",
        r.plain_env("Deployment") == ["ROLE"],
    );
    t.check(
        "split: ... and of the worker",
        r.plain_env("StatefulSet") == ["ROLE"],
    );
    t.check(
        "split: the front's file has no model, GitHub or workspace key",
        r.settings(Front).lacks(r"^(model|github|coder)\."),
    );
    t.check(
        "split: ... the worker's has no public URL, push or card signing (it serves no A2A)",
        r.settings(Worker)
            .lacks(r"^a2a\.(public_url|push|card_signing)"),
    );
    t.check(
        "split: ... and both files are keys of the schema",
        r.keys_in_schema(Front),
    );
    t.check("split: ... also the worker's", r.keys_in_schema(Worker));
    let r = t.render(
        tagged()
            .set("topology=split")
            .set("config.maxParallelToolCalls=6"),
    );
    t.check(
        "split: a setting both read is in both files (the front)",
        r.settings(Front)
            .count(r"^limits\.max_parallel_tool_calls=6$")
            == 1,
    );
    t.check(
        "split: ... and the worker's",
        r.settings(Worker)
            .count(r"^limits\.max_parallel_tool_calls=6$")
            == 1,
    );
    let r = t.render(tagged().set("config.role=control-plane"));
    t.check(
        "a control plane has one file",
        r.raw_doc("ConfigMap").count(r"^  adam.yaml: \|$") == 1,
    );
    t.check(
        "a control plane's file has no model, GitHub or workspace key",
        r.settings(Worker).lacks(r"^(model|github|coder)\."),
    );
    t.check(
        "a control plane keeps ROLE in the env, and only it",
        r.plain_env("StatefulSet") == ["ROLE"],
    );
    let r = t.render(tagged().set("config.role=worker"));
    t.check(
        "the worker role has its file, with the model",
        r.settings(Worker).count(r"^model\.alias=") == 1,
    );
    t.check(
        "the worker role keeps ROLE in the env, and only it",
        r.plain_env("StatefulSet") == ["ROLE"],
    );

    // Per-pod values stay variables: the pod's own name, the release, the namespace.
    let r = t.render(
        tagged()
            .set("workspace.placement=isolated")
            .set("replicaCount=2"),
    );
    t.check("WORKER_ID stays a variable of the pod (a file shared by the pods cannot hold its own name)", r.raw_doc("StatefulSet").has("^            - name: WORKER_ID$") && r.raw_doc("StatefulSet").has("^                  fieldPath: metadata.name$") && r.settings(Worker).lacks("worker_id"));
    let r = t.render(tagged().set("runPods.enabled=true"));
    t.check("run pods: RUN_POD_INSTANCE and the pod's namespace stay variables, the other RUN_POD_* are in the file", r.plain_env("StatefulSet") == ["RUN_POD_INSTANCE"] && r.raw_doc("StatefulSet").has("^                  fieldPath: metadata.namespace$") && r.settings(Worker).lacks(r"^run_pod\.(instance|namespace)=") && r.settings(Worker).has(r"^run_pod\.container="));
    t.check("run pods: one mount of adam.yaml, in the coder container (the git sandbox and the run pods read none)", r.raw_doc("StatefulSet").count("mountPath: /etc/adam/adam.yaml") == 1);

    // The environment is the layer above the file: config.extraEnv is still rendered as a variable of the pod, and the file
    // keeps its key (the binary reads the environment last, so the variable wins).
    let r = t.render(
        tagged()
            .string("config.extraEnv.WORKERS=9")
            .string("config.extraEnv.MODEL_AUTH=device"),
    );
    t.check(
        "extraEnv: WORKERS and MODEL_AUTH are variables of the pod",
        r.plain_env("StatefulSet") == ["MODEL_AUTH", "WORKERS"],
    );
    t.check(
        "extraEnv: ... with the values given",
        r.raw_doc("StatefulSet").env_value("WORKERS") == "9",
    );
    t.check(
        "extraEnv: ... and the file still has its own workers, which the variable beats",
        r.settings(Worker).count("^workers=4$") == 1,
    );
    let r = t.render(
        tagged()
            .set("topology=split")
            .string("config.extraEnv.MAX_PARALLEL_TOOL_CALLS=3"),
    );
    t.check(
        "extraEnv: on the split front, ROLE and the variable are what is in env",
        r.plain_env("Deployment") == ["MAX_PARALLEL_TOOL_CALLS", "ROLE"],
    );

    // A rich render: every key it writes is a key of the schema, and no secret is a value in the file.
    let prod = t.production();
    let r = t.render(tagged().values(&prod));
    t.check(
        "production values: every key of the file is a key of the schema",
        r.keys_in_schema(Worker),
    );
    t.check(
        "production values: no secret has a literal in the file, each is a ${VAR} reference",
        r.settings(Worker).has(r"^model\.api_key=")
            && r.settings(Worker)
                .grep(SECRETS)
                .iter()
                .all(|l| Text::new(*l).has(r"=\$\{[A-Z0-9_]*\}$")),
    );
    let extra = extra_env(&prod);
    let mut allowed = vec!["ROLE", "RUN_POD_INSTANCE"];
    allowed.extend(extra.iter().map(String::as_str));
    t.check("production values: only ROLE, RUN_POD_INSTANCE and the extraEnv of the values are plain variables", r.only_plain_env("StatefulSet", &allowed));
    for g in [
        "combined",
        "run-pods",
        "a2a-split",
        "cache",
        "database-pool",
    ] {
        let r = t.golden(g);
        t.check(
            &format!("golden {g}: no non-secret setting is left in the StatefulSet's env"),
            r.only_plain_env("StatefulSet", &["ROLE", "RUN_POD_INSTANCE"]),
        );
        t.check(
            &format!("golden {g}: every key of its file is a key of the schema"),
            r.keys_in_schema(Worker),
        );
    }
    let r = t.golden("a2a-split");
    t.check(
        "golden a2a-split: the front's file too, and only ROLE in the front's env",
        r.keys_in_schema(Front),
    );
    t.check(
        "golden a2a-split: ... only ROLE",
        r.plain_env("Deployment") == ["ROLE"],
    );
}
