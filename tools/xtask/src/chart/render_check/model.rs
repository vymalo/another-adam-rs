//! The model's settings: reasoning, wire, context window, tool calls at once, and the process pools of the commands.

use super::*;

pub fn run(t: &mut Sheet) {
    let r = t.render(tagged());
    t.check(
        "the default render equals tests/golden/combined.yaml",
        r.is_golden("combined"),
    );
    // Nothing needs ordinal ordering (a worker's identity is its pod name; one database, one volume), and OrderedReady would
    // serialise every replica start behind the previous one's readiness.
    t.check(
        "the StatefulSet starts its replicas together (Parallel)",
        r.sts().has("^  podManagementPolicy: Parallel$"),
    );

    // The model's reasoning (ADR 0020 of adam-rs): MODEL_EXTRA_BODY is a value of the chart, not a secret,
    // empty by default (nothing is rendered), and a JSON object when it is set. MODEL_ECHO_REASONING likewise.
    t.check(
        "by default no MODEL_EXTRA_BODY and no MODEL_ECHO_REASONING are rendered",
        r.lacks("MODEL_EXTRA_BODY|MODEL_ECHO_REASONING"),
    );
    let r = t.render(
        tagged()
            .set("config.modelExtraBody.reasoning_effort=medium")
            .set("config.modelEchoReasoning=reasoning_content"),
    );
    t.check(
        "a map becomes MODEL_EXTRA_BODY as compact JSON, in the StatefulSet's env",
        r.sts().has("name: MODEL_EXTRA_BODY"),
    );
    t.check(
        "... with the object as its value, a mapping in adam.yaml",
        r.settings(Worker)
            .line("model.extra_body.reasoning_effort=medium"),
    );
    t.check(
        "... and it is a plain value, never a secret reference",
        r.doc("Secret").lacks("MODEL_EXTRA_BODY"),
    );
    t.check(
        "config.modelEchoReasoning becomes MODEL_ECHO_REASONING",
        r.sts().has(r#"value: "reasoning_content""#),
    );
    let vals = r#"config:
  modelExtraBody: |
    {"thinking": {"type": "enabled"}}
"#;
    let r = t.render(tagged().values(vals));
    t.check(
        "a JSON string is taken as written",
        r.sts().has("name: MODEL_EXTRA_BODY"),
    );
    let r = t.render(tagged().values(vals).set("config.role=control-plane"));
    t.check(
        "a control plane runs no model: it renders neither variable",
        r.lacks("MODEL_EXTRA_BODY|MODEL_ECHO_REASONING"),
    );
    for bad in [
        "{oops",
        "[1]",
        r#""text""#,
        r#"{"model":"x"}"#,
        r#"{"stream":true}"#,
    ] {
        let vals = &format!("config:\n  modelExtraBody: '{bad}'\n");
        t.refused(
            &format!("modelExtraBody {bad} is refused"),
            tagged().values(vals),
        );
    }
    let vals = r#"config:
  modelExtraBody: |
    {"thinking": {"type": "enabled"}}
"#;
    t.refused(
        "modelExtraBody and extraEnv MODEL_EXTRA_BODY together are refused",
        tagged()
            .values(vals)
            .string("config.extraEnv.MODEL_EXTRA_BODY={}"),
    );
    t.refused(
        "modelEchoReasoning other than reasoning_content or reasoning is refused",
        tagged().set("config.modelEchoReasoning=yes"),
    );
    t.refused(
        "modelEchoReasoning and extraEnv MODEL_ECHO_REASONING together are refused",
        tagged()
            .set("config.modelEchoReasoning=reasoning_content")
            .string("config.extraEnv.MODEL_ECHO_REASONING=reasoning"),
    );
    // The model wire (ADR 0097): MODEL_WIRE is rendered only when config.modelWire is set, so every existing
    // value renders what it did (the default render equals the golden above).
    t.check(
        "by default no MODEL_WIRE is rendered",
        r.lacks("MODEL_WIRE"),
    );
    for wire in ["responses", "chat", "anthropic"] {
        let r = t.render(tagged().set(&format!("config.modelWire={wire}")));
        t.check(
            &format!("config.modelWire={wire} becomes MODEL_WIRE in the StatefulSet's env"),
            r.sts().has("name: MODEL_WIRE"),
        );
        t.check(
            "... with its value",
            r.sts().has(&format!(r#"value: "{wire}""#)),
        );
    }
    let r = t.render(
        tagged()
            .set("config.modelWire=chat")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane runs no model: it renders no MODEL_WIRE",
        r.lacks("MODEL_WIRE"),
    );
    t.refused(
        "modelWire other than responses, chat or anthropic is refused",
        tagged().set("config.modelWire=grpc"),
    );
    t.refused(
        "modelWire and extraEnv MODEL_WIRE together are refused",
        tagged()
            .set("config.modelWire=chat")
            .string("config.extraEnv.MODEL_WIRE=chat"),
    );
    // The settings of the anthropic wire: rendered only when set, and only beside modelWire=anthropic.
    let r = t.render(tagged().set("config.modelWire=anthropic"));
    t.check(
        "modelWire=anthropic alone renders no MODEL_ANTHROPIC_* (the binary's defaults)",
        r.lacks("MODEL_ANTHROPIC"),
    );
    let r = t.render(
        tagged()
            .set("config.modelWire=anthropic")
            .set("config.modelAnthropicAuth=bearer")
            .string("config.modelAnthropicVersion=2023-06-01"),
    );
    t.check(
        "config.modelAnthropicAuth becomes MODEL_ANTHROPIC_AUTH",
        r.sts().has("name: MODEL_ANTHROPIC_AUTH"),
    );
    t.check("... with its value", r.sts().has(r#"value: "bearer""#));
    t.check(
        "config.modelAnthropicVersion becomes MODEL_ANTHROPIC_VERSION",
        r.sts().has("name: MODEL_ANTHROPIC_VERSION"),
    );
    t.check("... with its value", r.sts().has(r#"value: "2023-06-01""#));
    let r = t.render(
        tagged()
            .set("config.modelWire=anthropic")
            .set("config.modelAnthropicAuth=bearer")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane runs no model: it renders no MODEL_ANTHROPIC_*",
        r.lacks("MODEL_ANTHROPIC"),
    );
    t.refused(
        "modelAnthropicAuth other than x-api-key or bearer is refused",
        tagged()
            .set("config.modelWire=anthropic")
            .set("config.modelAnthropicAuth=basic"),
    );
    t.refused(
        "modelAnthropicAuth without modelWire anthropic is refused",
        tagged().set("config.modelAnthropicAuth=bearer"),
    );
    t.refused(
        "modelAnthropicVersion on the chat wire is refused",
        tagged()
            .set("config.modelWire=chat")
            .string("config.modelAnthropicVersion=2023-06-01"),
    );
    t.refused(
        "modelAnthropicAuth and extraEnv MODEL_ANTHROPIC_AUTH together are refused",
        tagged()
            .set("config.modelWire=anthropic")
            .set("config.modelAnthropicAuth=bearer")
            .string("config.extraEnv.MODEL_ANTHROPIC_AUTH=bearer"),
    );
    // The model's context window (ADR 0032 and ADR 0088 of adam-rs): DEFAULT_MODEL_CONTEXT_WINDOW, a count of
    // tokens, nothing by default. It rendered MODEL_CONTEXT_WINDOW, now the binary's deprecated alias, before.
    let r = t.render(tagged());
    t.check(
        "by default no context window is rendered",
        r.lacks("CONTEXT_WINDOW"),
    );
    for window in ["1000000", "9007199254740991", r#""131072""#] {
        let vals = &format!("config:\n  modelContextWindow: {window}\n");
        let r = t.render(tagged().values(vals));
        // Helm reads the numbers of a values file as floats: 1000000 must not become 1e+06.
        t.check(&format!("modelContextWindow {window} from a values file is DEFAULT_MODEL_CONTEXT_WINDOW in full"), r.sts().env_is("DEFAULT_MODEL_CONTEXT_WINDOW", &window.replace('"', "")));
    }
    let r = t.render(tagged().set("config.modelContextWindow=131072"));
    t.check(
        "... and from --set",
        r.sts().env_is("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
    );
    t.check(
        "... and never the deprecated MODEL_CONTEXT_WINDOW",
        r.lacks("- name: MODEL_CONTEXT_WINDOW"),
    );
    let r = t.render(
        tagged()
            .set("config.modelContextWindow=131072")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane runs no model: no context window",
        r.lacks("CONTEXT_WINDOW"),
    );
    let r = t.render(
        tagged()
            .set("config.modelContextWindow=131072")
            .set("topology=split"),
    );
    t.check(
        "split: the worker StatefulSet has it",
        r.sts().env_is("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
    );
    t.check(
        "split: the front has not",
        r.doc("Deployment").lacks("CONTEXT_WINDOW"),
    );
    for bad in ["0", "-1", "1.5", "9007199254740992", "lots", "true"] {
        let vals = &format!("config:\n  modelContextWindow: {bad}\n");
        t.refused(
            &format!("modelContextWindow {bad} is refused"),
            tagged().values(vals),
        );
    }
    for name in ["DEFAULT_MODEL_CONTEXT_WINDOW", "MODEL_CONTEXT_WINDOW"] {
        t.refused(
            &format!("modelContextWindow and extraEnv {name} together are refused"),
            tagged()
                .set("config.modelContextWindow=131072")
                .string(&format!("config.extraEnv.{name}=131072")),
        );
    }
    // The tool calls of a model turn that run at once (ADR 0049): MAX_PARALLEL_TOOL_CALLS, nothing by default.
    let r = t.render(tagged());
    t.check(
        "by default no MAX_PARALLEL_TOOL_CALLS is rendered",
        r.lacks("MAX_PARALLEL_TOOL_CALLS"),
    );
    for limit in ["1", "4", "32"] {
        let vals = &format!("config:\n  maxParallelToolCalls: {limit}\n");
        let r = t.render(tagged().values(vals));
        t.check(
            &format!("maxParallelToolCalls {limit} from a values file is MAX_PARALLEL_TOOL_CALLS"),
            r.sts().env_is("MAX_PARALLEL_TOOL_CALLS", limit),
        );
    }
    let r = t.render(tagged().set("config.maxParallelToolCalls=6"));
    t.check(
        "... and from --set",
        r.sts().env_is("MAX_PARALLEL_TOOL_CALLS", "6"),
    );
    t.check("... once", r.count("name: MAX_PARALLEL_TOOL_CALLS") == 1);
    let r = t.render(
        tagged()
            .set("config.maxParallelToolCalls=6")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane reads it too: the session bounds a start.config is held to (ADR 0054)",
        r.sts().has("name: MAX_PARALLEL_TOOL_CALLS"),
    );
    let r = t.render(
        tagged()
            .set("config.maxParallelToolCalls=6")
            .set("topology=split"),
    );
    t.check(
        "split: the worker StatefulSet has it",
        r.sts().env_is("MAX_PARALLEL_TOOL_CALLS", "6"),
    );
    t.check(
        "split: the front has it too, for the same bounds",
        r.doc("Deployment").has("name: MAX_PARALLEL_TOOL_CALLS"),
    );
    for bad in ["0", "-1", "33", "2.5", "lots", "true"] {
        let vals = &format!("config:\n  maxParallelToolCalls: {bad}\n");
        t.refused(
            &format!("maxParallelToolCalls {bad} is refused"),
            tagged().values(vals),
        );
    }
    t.refused(
        "maxParallelToolCalls and extraEnv MAX_PARALLEL_TOOL_CALLS together are refused",
        tagged()
            .set("config.maxParallelToolCalls=6")
            .string("config.extraEnv.MAX_PARALLEL_TOOL_CALLS=6"),
    );
    // The process pools and the limits of one command (ADR 0065): nothing by default, so the golden does not move.
    let r = t.render(tagged());
    t.check(
        "by default no process pool or command limit is rendered",
        r.lacks("name: (MAX_PROCESSES|MAX_GIT_PROCESSES|COMMAND_MEMORY_MAX|COMMAND_CPU_MAX)$"),
    );
    let r = t.render(
        tagged()
            .set("config.maxProcesses=8")
            .set("config.maxGitProcesses=3")
            .set("config.commandMemoryMax=2GB")
            .set("config.commandCpuMax=500m"),
    );
    t.check(
        "maxProcesses is MAX_PROCESSES",
        r.sts().env_is("MAX_PROCESSES", "8"),
    );
    t.check(
        "maxGitProcesses is MAX_GIT_PROCESSES",
        r.sts().env_is("MAX_GIT_PROCESSES", "3"),
    );
    t.check(
        "commandMemoryMax is COMMAND_MEMORY_MAX",
        r.sts().env_is("COMMAND_MEMORY_MAX", "2GB"),
    );
    t.check(
        "commandCpuMax is COMMAND_CPU_MAX",
        r.sts().env_is("COMMAND_CPU_MAX", "500m"),
    );
    t.check(
        "... each once",
        r.count("name: (MAX_PROCESSES|MAX_GIT_PROCESSES|COMMAND_MEMORY_MAX|COMMAND_CPU_MAX)$") == 4,
    );
    let r = t.render(
        tagged()
            .set("config.maxProcesses=8")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane runs no commands: no MAX_PROCESSES",
        r.lacks("MAX_PROCESSES"),
    );
    let r = t.render(tagged().set("config.maxProcesses=8").set("topology=split"));
    t.check(
        "split: the worker StatefulSet has MAX_PROCESSES",
        r.sts().env_is("MAX_PROCESSES", "8"),
    );
    t.check(
        "split: the front has not",
        r.doc("Deployment").lacks("MAX_PROCESSES"),
    );
    for bad in ["0", "257", "2.5", "lots", "true"] {
        t.refused(
            &format!("maxProcesses {bad} is refused"),
            tagged().string(&format!("config.maxProcesses={bad}")),
        );
    }
    for bad in ["0", "65", "2.5", "lots"] {
        t.refused(
            &format!("maxGitProcesses {bad} is refused"),
            tagged().string(&format!("config.maxGitProcesses={bad}")),
        );
    }
    t.refused(
        "maxProcesses and extraEnv MAX_PROCESSES together are refused",
        tagged()
            .set("config.maxProcesses=8")
            .string("config.extraEnv.MAX_PROCESSES=8"),
    );
    t.refused(
        "commandCpuMax and extraEnv COMMAND_CPU_MAX together are refused",
        tagged()
            .set("config.commandCpuMax=1")
            .string("config.extraEnv.COMMAND_CPU_MAX=1"),
    );
}
