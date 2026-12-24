//! The optional A2A features (`a2a.*`, ADR 0030), the access tier cap and the upload limit.

use super::*;

const A2A_VARS: &str = "A2A_PUSH_ALLOWED_URLS|A2A_PUSH_ALLOW_PRIVATE|A2A_PUSH_GIVE_UP_AFTER_SECS|A2A_PUSH_REQUEST_TIMEOUT_SECS|A2A_CARD_SIGNING_";

pub fn run(t: &mut Sheet) {
    // Optional A2A features (a2a.*, ADR 0030 of adam-rs): push notifications and the signature of the agent card.
    // Both are off by default and then invisible (the golden above, byte for byte); each belongs to the pod that
    // serves A2A. The key is a Secret you manage, mounted, never a value of the chart.
    let r = t.render(tagged());
    t.check(
        "a2a off: none of its variables, and no signing volume",
        r.lacks(&format!("{A2A_VARS}|card-signing")),
    );
    t.check(
        "a2a off: the default render is still the golden",
        r.is_golden("combined"),
    );
    let r = t.render(
        tagged()
            .json("a2a.push.allowedUrls=[]")
            .set("a2a.cardSigning.secretName="),
    );
    t.check(
        "a2a off, set explicitly (empty list, empty name): the render equals the golden",
        r.is_golden("combined"),
    );

    let r = t
        .render(tagged().set("a2a.push.allowedUrls={https://hooks.example.com/a2a/,*.partner.io}"));
    t.check(
        "push on: the allow-list is A2A_PUSH_ALLOWED_URLS, joined by commas, in the StatefulSet",
        r.sts()
            .has(r#"value: "https://hooks.example.com/a2a/,\*.partner.io""#),
    );
    t.check(
        "push on: the delivery bounds are rendered, with their defaults",
        r.sts().has("name: A2A_PUSH_GIVE_UP_AFTER_SECS"),
    );
    t.check(
        "push on: give up after an hour by default",
        r.sts().has(r#"value: "3600""#),
    );
    t.check(
        "push on: the request timeout is 15 s by default",
        r.sts().has(r#"value: "15""#),
    );
    t.check(
        "push on: private addresses stay off (no A2A_PUSH_ALLOW_PRIVATE)",
        r.lacks("A2A_PUSH_ALLOW_PRIVATE"),
    );
    t.check(
        "push on: no card-signing variable or volume",
        r.lacks("A2A_CARD_SIGNING_|card-signing"),
    );
    t.check(
        "push on: no Secret object and no webhook credential anywhere",
        r.lacks("^kind: Secret$"),
    );
    let r = t.render(
        tagged()
            .set("a2a.push.allowedUrls={hooks.example.com}")
            .set("a2a.push.giveUpAfterSecs=60")
            .set("a2a.push.requestTimeoutSecs=5"),
    );
    t.check("push: the bounds are values", r.sts().has(r#"value: "60""#));
    let r = t.render(
        tagged()
            .set("a2a.push.allowedUrls={127.0.0.1:9000}")
            .set("a2a.push.allowPrivateAddresses=true"),
    );
    t.check(
        "push, development switch: A2A_PUSH_ALLOW_PRIVATE is rendered",
        r.sts().has("name: A2A_PUSH_ALLOW_PRIVATE"),
    );

    let r = t.render(tagged().set("a2a.cardSigning.secretName=coder-card-key"));
    t.check(
        "signing on: A2A_CARD_SIGNING_KEY_FILE names the mounted file",
        r.sts()
            .has(r#"value: "/var/run/secrets/card-signing/private-key.pem""#),
    );
    t.check(
        "signing on: the Secret is mounted read-only",
        r.sts().has("mountPath: /var/run/secrets/card-signing"),
    );
    t.check(
        "signing on: ... from the Secret that was named, key private-key.pem",
        r.sts().has("secretName: coder-card-key"),
    );
    t.check(
        "signing on: ... group-readable only (0440)",
        r.sts().has("defaultMode: 0440"),
    );
    t.check(
        "signing on: no key id and no jku unless set",
        r.lacks("A2A_CARD_SIGNING_KEY_ID|A2A_CARD_SIGNING_JKU"),
    );
    t.check("signing on: push stays off", r.lacks("A2A_PUSH_"));
    let r = t.render(
        tagged()
            .set("a2a.cardSigning.secretName=coder-card-key")
            .set("a2a.cardSigning.keyId=key-1")
            .set("a2a.cardSigning.jku=https://coder.example.com/.well-known/jwks.json"),
    );
    t.check(
        "signing: keyId and jku are rendered when set",
        r.sts()
            .has(r#"value: "https://coder.example.com/.well-known/jwks.json""#),
    );
    t.check(
        "signing: ... the key id too",
        r.sts().has("name: A2A_CARD_SIGNING_KEY_ID"),
    );

    // topology=split: only the front serves A2A, so only the front has them; the worker has none of it.
    let r = t.render(
        tagged()
            .set("topology=split")
            .set("a2a.push.allowedUrls={hooks.example.com}")
            .set("a2a.cardSigning.secretName=coder-card-key"),
    );
    t.check(
        "split: the front has the allow-list",
        r.doc("Deployment").has("name: A2A_PUSH_ALLOWED_URLS"),
    );
    t.check(
        "split: the front has the signing key mounted",
        r.doc("Deployment")
            .has("mountPath: /var/run/secrets/card-signing"),
    );
    t.check(
        "split: the worker has no A2A variable of these",
        r.sts().lacks(A2A_VARS),
    );
    t.check(
        "split: the worker does not mount the key",
        r.sts().lacks("card-signing"),
    );
    t.check(
        "split with a2a on: the render equals tests/golden/a2a-split.yaml",
        r.is_golden("a2a-split"),
    );
    let r = t.render(tagged().set("topology=split"));
    t.check(
        "split, a2a off: the front has none of it either",
        r.lacks(&format!("{A2A_VARS}|card-signing")),
    );

    // Refusals: a mistake stops the render, not a rollout.
    t.refused(
        "refused: allowedUrls that is not a list",
        tagged().set("a2a.push.allowedUrls=hooks.example.com"),
    );
    t.refused(
        "refused: an entry with a space or a comma",
        tagged().set("a2a.push.allowedUrls={a.example.com b.example.com}"),
    );
    t.refused(
        "refused: an empty entry",
        tagged().json(r#"a2a.push.allowedUrls=[""]"#),
    );
    t.refused(
        "refused: plain http without the development switch",
        tagged().set("a2a.push.allowedUrls={http://hooks.example.com/}"),
    );
    let r = t.render(
        tagged()
            .set("a2a.push.allowedUrls={http://127.0.0.1:9000/}")
            .set("a2a.push.allowPrivateAddresses=true"),
    );
    t.check(
        "plain http is allowed beside the development switch",
        r.sts().has("name: A2A_PUSH_ALLOW_PRIVATE"),
    );
    let e = t.error(tagged().set("a2a.push.allowPrivateAddresses=true"));
    t.refused(
        "refused: the development switch without an allow-list",
        tagged().set("a2a.push.allowPrivateAddresses=true"),
    );
    t.check("... the error says it has no effect", e.has("no effect"));
    t.refused(
        "refused: allowPrivateAddresses that is not a boolean",
        tagged()
            .set("a2a.push.allowedUrls={hooks.example.com}")
            .string("a2a.push.allowPrivateAddresses=maybe"),
    );
    t.refused(
        "refused: a give-up bound of 0",
        tagged()
            .set("a2a.push.allowedUrls={hooks.example.com}")
            .set("a2a.push.giveUpAfterSecs=0"),
    );
    t.refused(
        "refused: a give-up bound beyond a week",
        tagged()
            .set("a2a.push.allowedUrls={hooks.example.com}")
            .set("a2a.push.giveUpAfterSecs=604801"),
    );
    t.refused(
        "refused: a request timeout beyond 120 s",
        tagged()
            .set("a2a.push.allowedUrls={hooks.example.com}")
            .set("a2a.push.requestTimeoutSecs=121"),
    );
    let e = t.error(tagged().set("a2a.cardSigning.keyId=key-1"));
    t.refused(
        "refused: a key id without a key",
        tagged().set("a2a.cardSigning.keyId=key-1"),
    );
    t.check("... the error names the Secret", e.has("secretName"));
    t.refused(
        "refused: a jku without a key",
        tagged().set("a2a.cardSigning.jku=https://x.example/jwks.json"),
    );
    t.refused(
        "refused: a Secret name that is not one",
        tagged().set("a2a.cardSigning.secretName=Not_A_Secret"),
    );
    t.refused(
        "refused: the allow-list in extraEnv beside the value",
        tagged()
            .set("a2a.push.allowedUrls={hooks.example.com}")
            .string("config.extraEnv.A2A_PUSH_ALLOWED_URLS=x"),
    );

    // accessTiers.max (MAX_ACCESS_TIER): nothing for the default, one variable for every role when set, and
    // only the four words (or empty) are accepted.
    let r = t.render(plain());
    t.check(
        "the default access tier cap renders no MAX_ACCESS_TIER (the coder's own default is auto)",
        r.lacks("name: MAX_ACCESS_TIER"),
    );
    let r = t.render(plain().set("accessTiers.max=bypass"));
    t.check(
        "accessTiers.max reaches the coder as MAX_ACCESS_TIER",
        r.count("name: MAX_ACCESS_TIER") == 1,
    );
    t.check("... with its value", r.has(r#"value: "bypass""#));
    let r = t.render(
        plain()
            .set("config.role=control-plane")
            .set("accessTiers.max=edits"),
    );
    t.check(
        "a control plane declares the cap too",
        r.count("name: MAX_ACCESS_TIER") == 1,
    );
    let r = t.render(plain().set("topology=split").set("accessTiers.max=plan"));
    t.check(
        "with topology=split the front and the worker both get it",
        r.count("name: MAX_ACCESS_TIER") == 2,
    );
    let r = t.render(plain().string("accessTiers.max= Auto "));
    t.check(
        "a padded, mixed-case cap is read as the word",
        r.has(r#"value: "auto""#),
    );
    let e = t.error(plain().set("accessTiers.max=root"));
    t.refused(
        "refused: a cap that is not a tier",
        plain().set("accessTiers.max=root"),
    );
    t.check(
        "... the error lists the tiers",
        e.has("plan, edits, auto or bypass"),
    );
    t.refused(
        "refused: the cap in extraEnv beside the value",
        plain()
            .set("accessTiers.max=edits")
            .string("config.extraEnv.MAX_ACCESS_TIER=bypass"),
    );

    // uploads.inlineMaxBytes (UPLOADS_INLINE_MAX_BYTES): nothing for the default, one variable per pod that serves A2A when set.
    let r = t.render(plain());
    t.check(
        "the default renders no UPLOADS_INLINE_MAX_BYTES (the binary's own default is 10 MiB)",
        r.lacks("name: UPLOADS_INLINE_MAX_BYTES"),
    );
    let r = t.render(plain().set("uploads.inlineMaxBytes=1048576"));
    t.check(
        "uploads.inlineMaxBytes reaches the coder as UPLOADS_INLINE_MAX_BYTES",
        r.count("name: UPLOADS_INLINE_MAX_BYTES") == 1,
    );
    t.check(
        "... as plain digits, not a float",
        r.has(r#"value: "1048576""#),
    );
    let r = t.render(
        plain()
            .set("topology=split")
            .string("uploads.inlineMaxBytes=2048"),
    );
    t.check(
        "with topology=split the front and the worker both get it",
        r.count("name: UPLOADS_INLINE_MAX_BYTES") == 2,
    );
    let r = t.render(plain().set("uploads.inlineMaxBytes=268435456"));
    t.check(
        "the ceiling itself (256 MiB) is accepted",
        r.has(r#"value: "268435456""#),
    );
    for bad in ["0", "-5", "ten", "1.5", "268435457"] {
        t.refused(
            &format!("refused: uploads.inlineMaxBytes {bad}"),
            plain().string(&format!("uploads.inlineMaxBytes={bad}")),
        );
    }
    t.refused(
        "refused: the limit in extraEnv beside the value",
        plain()
            .set("uploads.inlineMaxBytes=2048")
            .string("config.extraEnv.UPLOADS_INLINE_MAX_BYTES=1"),
    );
}
