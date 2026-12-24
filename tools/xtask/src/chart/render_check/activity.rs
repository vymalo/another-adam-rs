//! `GET /internal/activity` on a port of its own, with tokens of its own (ADR 0083).

use super::*;

fn activity() -> Values {
    tagged()
        .set("activity.enabled=true")
        .set("activity.tokensSecret.name=coder-activity")
        .set("activity.allowedNamespace=agent-platform")
}

/// Where the container of that kind reads its tokens from.
fn tokens(r: &Render, kind: &str) -> Text {
    r.doc(kind)
        .after("^            - name: ACTIVITY_BEARER_TOKENS$", 4)
}

/// The rule of the coder's NetworkPolicy that lets a namespace in, to the end of its ports.
fn rule_of(r: &Render, namespace: &str) -> Text {
    let policy = r.doc("NetworkPolicy");
    let name = format!("kubernetes.io/metadata.name: {namespace}");
    Text::new(
        policy
            .as_str()
            .lines()
            .skip_while(|l| !l.contains(&name))
            .take_while(|l| !l.starts_with("    - from:"))
            .fold(String::new(), |out, l| {
                out + l
                    + "
"
            }),
    )
}

pub fn run(t: &mut Sheet) {
    // GET /internal/activity on a port of its own, with tokens of its own (activity.*, adam ADR 0083). Off by
    // default and then invisible (the goldens, byte for byte); on, on the pods the Service selects, the tokens from
    // the Secret that was named and never a value, and the NetworkPolicy lets its caller reach that port only.
    // The policy rule that names agent-platform: from that line to the end of its ports.

    let r = t.render(tagged());
    t.check(
        "activity off: no ACTIVITY_ variable, no activity port",
        r.lacks("ACTIVITY_|name: activity$|targetPort: activity"),
    );
    t.check(
        "activity off: the default render is still the golden",
        r.is_golden("combined"),
    );
    let r = t.render(
        tagged()
            .set("activity.enabled=false")
            .set("activity.tokensSecret.name=coder-activity")
            .set("activity.port=9100")
            .set("activity.allowedNamespace=agent-platform"),
    );
    t.check(
        "activity off, its other values set: the render equals the golden",
        r.is_golden("combined"),
    );
    let r = t.render(tagged().set("topology=split"));
    t.check(
        "activity off, split: no ACTIVITY_ variable, no activity port",
        r.lacks("ACTIVITY_|name: activity$|targetPort: activity"),
    );

    let r = t.render(activity());
    t.check(
        "activity on: ACTIVITY_LISTEN_ADDR is the port, in the StatefulSet",
        r.sts().env_is("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081"),
    );
    t.check(
        "activity on: ACTIVITY_BEARER_TOKENS has no value ...",
        r.sts().env_value("ACTIVITY_BEARER_TOKENS").is_empty(),
    );
    t.check(
        "... it is a secretKeyRef to the Secret that was named",
        tokens(&r, "StatefulSet").has("secretKeyRef:")
            && tokens(&r, "StatefulSet").has("name: coder-activity$"),
    );
    t.check(
        "... under the default key",
        tokens(&r, "StatefulSet").has("key: ACTIVITY_BEARER_TOKENS$"),
    );
    t.check(
        "activity on: the container has the port activity",
        r.sts().has("containerPort: 8081$"),
    );
    t.check(
        "... named activity",
        r.sts().count("^            - name: activity$") == 1,
    );
    t.check(
        "activity on: the Service has a port activity, to the container's",
        r.doc("Service").has("targetPort: activity$"),
    );
    t.check("... on 8081", r.doc("Service").has("port: 8081$"));
    t.check(
        "activity on: the Service keeps its A2A port",
        r.doc("Service").has("targetPort: http$"),
    );
    t.check(
        "activity on: the policy lets agent-platform reach 8081",
        rule_of(&r, "agent-platform").has("port: 8081$"),
    );
    t.check(
        "... and not the A2A port",
        rule_of(&r, "agent-platform").lacks("port: 8080$"),
    );
    t.check(
        "activity on: the A2A rule still gives 8080 alone to the orchestrator's namespace",
        rule_of(&r, "another-agentic-system").has("port: 8080$")
            && rule_of(&r, "another-agentic-system").lacks("port: 8081$"),
    );
    t.check(
        "activity on: the chart renders no Secret, and no ExternalSecret key, for its tokens",
        r.lacks("^kind: Secret$|secretKey: ACTIVITY_"),
    );
    t.check(
        "activity on: the A2A variables are unchanged",
        r.sts().has("key: A2A_BEARER_TOKENS$"),
    );
    let r = t.render(
        activity()
            .set("activity.port=9100")
            .set("activity.tokensSecret.key=tokens"),
    );
    t.check(
        "activity: the port is a value",
        r.sts().env_is("ACTIVITY_LISTEN_ADDR", "0.0.0.0:9100"),
    );
    t.check(
        "... in the Service too",
        r.doc("Service").has("port: 9100$"),
    );
    t.check(
        "activity: the Secret's key is a value",
        tokens(&r, "StatefulSet").has("key: tokens$"),
    );
    let r = t.render(
        activity()
            .set("networkPolicy.enabled=false")
            .set("activity.allowedNamespace="),
    );
    t.check(
        "activity on without the NetworkPolicy: no namespace is needed",
        r.sts().has("name: ACTIVITY_LISTEN_ADDR$"),
    );

    // topology=split: the Service selects the front, so the front has it and the worker has none of it.
    let r = t.render(activity().set("topology=split"));
    t.check(
        "split: the front has ACTIVITY_LISTEN_ADDR",
        r.doc("Deployment")
            .env_is("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081"),
    );
    t.check(
        "split: the front has its tokens from the Secret",
        tokens(&r, "Deployment").has("name: coder-activity$"),
    );
    t.check(
        "split: the front has the port",
        r.doc("Deployment").has("containerPort: 8081$"),
    );
    t.check(
        "split: the worker has none of it",
        r.sts()
            .lacks("ACTIVITY_|containerPort: 8081|name: activity$"),
    );
    t.check(
        "split: the Service has the port",
        r.doc("Service").has("targetPort: activity$"),
    );

    // Refusals: a mistake stops the render, not a rollout.
    let e = t.error(
        tagged()
            .set("activity.enabled=true")
            .set("activity.allowedNamespace=agent-platform"),
    );
    t.refused(
        "refused: on without the tokens' Secret",
        tagged()
            .set("activity.enabled=true")
            .set("activity.allowedNamespace=agent-platform"),
    );
    t.check(
        "... the error names activity.tokensSecret.name",
        e.has("activity.tokensSecret.name"),
    );
    t.refused(
        "refused: a Secret name that is not one",
        activity().set("activity.tokensSecret.name=Not_A_Secret"),
    );
    t.refused(
        "refused: a key that is not one",
        activity().set("activity.tokensSecret.key=a b"),
    );
    t.refused(
        "refused: the A2A port",
        activity().set("activity.port=8080"),
    );
    t.refused(
        "refused: the GitHub MCP sidecar's port",
        activity().set("activity.port=8082"),
    );
    t.refused("refused: port 0", activity().set("activity.port=0"));
    t.refused(
        "refused: a port out of range",
        activity().set("activity.port=70000"),
    );
    t.refused(
        "refused: a port that is not a number",
        activity().set("activity.port=http"),
    );
    let e = t.error(
        tagged()
            .set("activity.enabled=true")
            .set("activity.tokensSecret.name=coder-activity"),
    );
    t.refused(
        "refused: on with the NetworkPolicy and no namespace",
        tagged()
            .set("activity.enabled=true")
            .set("activity.tokensSecret.name=coder-activity"),
    );
    t.check(
        "... the error names activity.allowedNamespace",
        e.has("activity.allowedNamespace"),
    );
    t.refused(
        "refused: a namespace that is not one",
        activity().set("activity.allowedNamespace=Not_A_Namespace"),
    );
    t.refused(
        "refused: enabled that is not a boolean",
        tagged().string("activity.enabled=maybe"),
    );
    t.refused(
        "refused: the tokens as a value in extraEnv, even with activity off",
        tagged().string("config.extraEnv.ACTIVITY_BEARER_TOKENS=t"),
    );
    t.refused(
        "refused: the address in extraEnv",
        activity().string("config.extraEnv.ACTIVITY_LISTEN_ADDR=0.0.0.0:9100"),
    );
}
