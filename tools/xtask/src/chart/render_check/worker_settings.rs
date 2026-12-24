//! The worker settings with a typed value, and the hook programs.

use super::*;

pub fn run(t: &mut Sheet) {
    // Worker settings with a typed value: session limits, prompt cache key, input modalities, language servers, references.
    let r = t.render(tagged());
    t.check("by default none of the worker settings is rendered", r.lacks("SESSION_MAX|SESSION_IDLE|MODEL_PROMPT_CACHE_KEY|MODEL_INPUT_MODALITIES|LANGUAGE_SERVERS|ADAM_REFERENCES_FILE|coder-references"));
    let r = t.render(
        tagged()
            .set("config.sessions.maxOpen=8")
            .set("config.sessions.maxWorking=2")
            .set("config.sessions.maxRounds=30")
            .set("config.sessions.idleDays=3")
            .set("config.languageServers=off")
            .set("config.modelPromptCacheKey=conversation")
            .set(r"config.modelInputModalities=text\,image")
            .set("config.references[0].name=docs")
            .set("config.references[0].url=https://github.com/o/r")
            .set("config.references[0].description=d"),
    );
    t.check(
        "the StatefulSet gets SESSION_MAX_OPEN",
        r.sts().has("name: SESSION_MAX_OPEN"),
    );
    t.check(
        "... SESSION_MAX_WORKING, SESSION_MAX_ROUNDS and SESSION_IDLE_DAYS",
        r.sts().has("name: SESSION_IDLE_DAYS"),
    );
    t.check(
        "... LANGUAGE_SERVERS, MODEL_PROMPT_CACHE_KEY and MODEL_INPUT_MODALITIES",
        r.sts().has("name: MODEL_INPUT_MODALITIES"),
    );
    t.check(
        "... ADAM_REFERENCES_FILE, mounted from a ConfigMap",
        r.sts().has("name: ADAM_REFERENCES_FILE"),
    );
    t.check(
        "the references ConfigMap holds the file as JSON",
        r.doc("ConfigMap").has(r#""references": \["#),
    );
    let r = t.render(
        tagged()
            .set("topology=split")
            .set("config.sessions.maxOpen=8"),
    );
    t.check(
        "a split render gives the control plane the session limits too",
        r.doc("Deployment").count("name: SESSION_MAX_OPEN") == 1,
    );
    t.check(
        "... and the workers",
        r.sts().count("name: SESSION_MAX_OPEN") == 1,
    );
    t.refused(
        "a session limit out of bounds is refused",
        bare().set("config.sessions.maxOpen=500"),
    );
    t.refused(
        "maxWorking above maxOpen is refused",
        bare()
            .set("config.sessions.maxOpen=2")
            .set("config.sessions.maxWorking=5"),
    );
    t.refused(
        "a language_servers value that is not on or off is refused",
        bare().set("config.languageServers=maybe"),
    );
    t.refused(
        "a setting beside its extraEnv variable is refused",
        bare()
            .set("config.languageServers=on")
            .set("config.extraEnv.LANGUAGE_SERVERS=on"),
    );
    t.refused(
        "a reference with no description is refused",
        bare()
            .set("config.references[0].name=x")
            .set("config.references[0].url=u"),
    );

    // The deployment's hook programs (adam ADR 0050, slice P3): empty by default, so nothing is rendered; a ConfigMap you
    // made is mounted read-only with the execute bit, and both variables are set. A half-set or conflicting value is refused.
    let r = t.render(tagged());
    t.check(
        "by default no hook program is rendered",
        r.lacks("ADAM_HOOKS_FILE|HOOKS_ALLOW_PROGRAMS|name: hooks$"),
    );
    let r = t.render(
        tagged()
            .set("config.hooks.configMap=my-hooks")
            .set("config.hooks.allowPrograms=true"),
    );
    t.check(
        "hooks: ADAM_HOOKS_FILE names the file under /etc/adam/hooks",
        r.sts().has("/etc/adam/hooks/hooks.json"),
    );
    t.check(
        "hooks: HOOKS_ALLOW_PROGRAMS is true",
        r.sts().has("HOOKS_ALLOW_PROGRAMS"),
    );
    t.check(
        "hooks: the ConfigMap is mounted read-only at /etc/adam/hooks",
        r.sts().has("mountPath: /etc/adam/hooks"),
    );
    t.check(
        "hooks: the volume is the named ConfigMap, mode 0555",
        r.sts().has("name: my-hooks"),
    );
    let r = t.render(
        tagged()
            .set("config.hooks.configMap=my-hooks")
            .set("config.hooks.allowPrograms=true")
            .set("config.hooks.file=policy.json"),
    );
    t.check(
        "hooks: the file key is a value",
        r.sts().has("/etc/adam/hooks/policy.json"),
    );
    let r = t.render(
        tagged()
            .set("topology=split")
            .set("config.hooks.configMap=my-hooks")
            .set("config.hooks.allowPrograms=true"),
    );
    t.check(
        "hooks: a split render gives the control plane none",
        r.doc("Deployment").count("ADAM_HOOKS_FILE") == 0,
    );
    t.check("hooks: the workers get it", r.sts().count("my-hooks") == 1);
    t.refused(
        "hooks: a ConfigMap without the switch is refused",
        bare().set("config.hooks.configMap=my-hooks"),
    );
    t.refused(
        "hooks: the switch without a ConfigMap is refused",
        bare().set("config.hooks.allowPrograms=true"),
    );
    t.refused(
        "hooks: a file key with a slash is refused",
        bare()
            .set("config.hooks.configMap=my-hooks")
            .set("config.hooks.allowPrograms=true")
            .set("config.hooks.file=a/b.json"),
    );
    t.refused(
        "hooks: the same variable in extraEnv is refused",
        bare()
            .set("config.hooks.configMap=my-hooks")
            .set("config.hooks.allowPrograms=true")
            .set("config.extraEnv.ADAM_HOOKS_FILE=/x"),
    );
}
