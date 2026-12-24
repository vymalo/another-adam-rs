//! The coder's memory and its promotion (ADR 0081, ADR 0096), and the signing that is gone (ADR 0104).

use super::*;

fn promo_a2a() -> Values {
    bare()
        .set("config.memory.urlSecret.name=m")
        .set("config.memory.urlSecret.key=k")
        .set("config.siMemoryDir=/m")
        .set("config.memoryPromotion.mode=a2a")
}

pub fn run(t: &mut Sheet) {
    // The coder's memory (adam ADR 0081): empty by default, so nothing is rendered; the folder is mounted where it is
    // named, the L2 URL comes from a Secret and is never a literal, and a bad value is refused.
    let r = t.render(tagged());
    t.check(
        "by default no memory variable and no memory volume is rendered",
        r.lacks("SI_MEMORY|MEMORY_URL|si-memory"),
    );
    let r = t.render(tagged().set("config.siMemory=off"));
    t.check(
        "config.siMemory alone renders SI_MEMORY and nothing else of the memory",
        r.sts().has("name: SI_MEMORY$"),
    );
    t.check(
        "... with its value",
        r.sts().has(r#"name: SI_MEMORY$|value: "off""#),
    );
    t.check(
        "... and no folder, no volume and no URL",
        r.lacks("SI_MEMORY_DIR|MEMORY_URL|si-memory"),
    );
    let r = t.render(
        tagged()
            .set("config.siMemoryDir=/var/lib/adam/memory")
            .set("config.memory.urlSecret.name=coder-memory")
            .set("config.memory.urlSecret.key=url"),
    );
    t.check(
        "config.siMemoryDir renders SI_MEMORY_DIR",
        r.sts().has(r#"value: "/var/lib/adam/memory""#),
    );
    t.check(
        "... mounted at that path",
        r.sts().has("mountPath: /var/lib/adam/memory"),
    );
    t.check(
        "... from an emptyDir when no claim is named",
        r.sts().has(r"^          emptyDir: \{\}$"),
    );
    t.check(
        "... and SI_MEMORY stays unset (the binary's own default, on)",
        r.sts().lacks("name: SI_MEMORY$"),
    );
    t.check(
        "config.memory.urlSecret renders MEMORY_URL from that Secret's key",
        r.sts().has("name: coder-memory"),
    );
    t.check(
        "... as a secretKeyRef, never a literal value",
        r.sts().after("name: MEMORY_URL$", 1).has("valueFrom:"),
    );
    let r = t.render(
        tagged()
            .set("config.siMemoryDir=/var/lib/adam/memory")
            .set("config.siMemoryClaim=coder-memory"),
    );
    t.check(
        "config.siMemoryClaim mounts that claim at the folder",
        r.sts().has("claimName: coder-memory"),
    );
    let r = t.render(
        tagged()
            .set("topology=split")
            .set("config.siMemoryDir=/var/lib/adam/memory")
            .set("config.siMemory=on")
            .set("config.memory.urlSecret.name=m")
            .set("config.memory.urlSecret.key=k"),
    );
    t.check(
        "a split render gives the workers the memory",
        r.sts().has("name: SI_MEMORY_DIR"),
    );
    t.check(
        "... and the control plane none of it",
        r.doc("Deployment").lacks("SI_MEMORY|MEMORY_URL|si-memory"),
    );
    t.refused(
        "a config.siMemory that is not on or off is refused",
        bare().set("config.siMemory=maybe"),
    );
    t.refused(
        "a relative config.siMemoryDir is refused",
        bare().set("config.siMemoryDir=memory"),
    );
    t.refused(
        "a config.siMemoryClaim with no folder is refused",
        bare().set("config.siMemoryClaim=c"),
    );
    t.refused(
        "a MEMORY_URL Secret without its key is refused",
        bare().set("config.memory.urlSecret.name=m"),
    );

    // The promotion pass (adam ADR 0096 decision 7): an empty mode renders nothing (the default render is the golden),
    // the delegate's token comes from a Secret and is never a literal, and a bad value is refused as the binary would.
    let r = t.render(tagged());
    t.check(
        "by default no promotion variable is rendered",
        r.lacks("MEMORY_PROMOTION"),
    );
    let r = t.render(
        tagged()
            .set("config.memoryPromotion.url=https://judge.example")
            .set("config.memoryPromotion.schedule=0 3 * * *"),
    );
    t.check(
        "a url and a schedule beside an empty mode render nothing",
        r.lacks("MEMORY_PROMOTION"),
    );
    let r = t.render(
        tagged()
            .set("config.memory.urlSecret.name=m")
            .set("config.memory.urlSecret.key=k")
            .set("config.siMemoryDir=/var/lib/adam/memory")
            .set("config.memoryPromotion.mode=builtin")
            .set("config.memoryPromotion.schedule=0 3 * * *")
            .set("config.memoryPromotion.timeout=30m"),
    );
    t.check(
        "mode builtin renders MEMORY_PROMOTION",
        r.sts().has("name: MEMORY_PROMOTION$"),
    );
    t.check(
        "... with its value",
        r.sts().has(r#"name: MEMORY_PROMOTION$|value: "builtin""#),
    );
    t.check(
        "... and its schedule",
        r.sts()
            .has(r#"name: MEMORY_PROMOTION_SCHEDULE$|value: "0 3 \* \* \*""#),
    );
    t.check(
        "... and its timeout",
        r.sts()
            .has(r#"name: MEMORY_PROMOTION_TIMEOUT$|value: "30m""#),
    );
    t.check(
        "... and no delegate url or token",
        r.sts().lacks("MEMORY_PROMOTION_(URL|TOKEN)"),
    );
    let r = t.render(
        tagged()
            .set("config.memory.urlSecret.name=m")
            .set("config.memory.urlSecret.key=k")
            .set("config.siMemoryDir=/var/lib/adam/memory")
            .set("config.memoryPromotion.mode=a2a")
            .set("config.memoryPromotion.url=https://judge.example/a2a")
            .set("config.memoryPromotion.tokenSecret.name=judge")
            .set("config.memoryPromotion.tokenSecret.key=token"),
    );
    t.check(
        "mode a2a renders the delegate's url",
        r.sts()
            .has(r#"name: MEMORY_PROMOTION_URL$|value: "https://judge.example/a2a""#),
    );
    t.check(
        "... and its token from a Secret's key",
        r.sts()
            .has("name: MEMORY_PROMOTION_TOKEN$|name: judge|key: token"),
    );
    t.check(
        "... never as a literal value",
        r.sts()
            .after("name: MEMORY_PROMOTION_TOKEN$", 1)
            .has("valueFrom:"),
    );
    t.check(
        "... and no schedule while it is empty (the binary's default applies)",
        r.sts().lacks("MEMORY_PROMOTION_(SCHEDULE|TIMEOUT)"),
    );
    let r = t.render(
        tagged()
            .set("topology=split")
            .set("config.memory.urlSecret.name=m")
            .set("config.memory.urlSecret.key=k")
            .set("config.siMemoryDir=/var/lib/adam/memory")
            .set("config.memoryPromotion.mode=builtin"),
    );
    t.check(
        "a split render gives the workers the promotion",
        r.sts().has("name: MEMORY_PROMOTION$"),
    );
    t.check(
        "... and the control plane none of it",
        r.doc("Deployment").lacks("MEMORY_PROMOTION"),
    );
    t.refused(
        "a mode that is not off, builtin or a2a is refused",
        bare().set("config.memoryPromotion.mode=sometimes"),
    );
    t.refused(
        "a pass with no L2 is refused",
        bare()
            .set("config.siMemoryDir=/m")
            .set("config.memoryPromotion.mode=builtin"),
    );
    t.refused(
        "a pass with no L1 folder is refused",
        bare()
            .set("config.memory.urlSecret.name=m")
            .set("config.memory.urlSecret.key=k")
            .set("config.memoryPromotion.mode=builtin"),
    );
    t.refused(
        "a2a without a url is refused",
        promo_a2a()
            .set("config.memoryPromotion.tokenSecret.name=j")
            .set("config.memoryPromotion.tokenSecret.key=t"),
    );
    t.refused(
        "a2a without a token Secret is refused",
        promo_a2a().set("config.memoryPromotion.url=https://judge.example"),
    );
    t.refused(
        "a2a with a plain http url off loopback is refused",
        promo_a2a()
            .set("config.memoryPromotion.url=http://judge.example")
            .set("config.memoryPromotion.tokenSecret.name=j")
            .set("config.memoryPromotion.tokenSecret.key=t"),
    );
    t.renders(
        "a2a with a loopback http url is accepted",
        promo_a2a()
            .set("config.memoryPromotion.url=http://127.0.0.1:9000/a2a")
            .set("config.memoryPromotion.tokenSecret.name=j")
            .set("config.memoryPromotion.tokenSecret.key=t"),
    );
    t.refused(
        "a token Secret without its key is refused",
        promo_a2a()
            .set("config.memoryPromotion.url=https://judge.example")
            .set("config.memoryPromotion.tokenSecret.name=j"),
    );
    t.refused(
        "a delegate url beside mode builtin is refused",
        bare()
            .set("config.memory.urlSecret.name=m")
            .set("config.memory.urlSecret.key=k")
            .set("config.siMemoryDir=/m")
            .set("config.memoryPromotion.mode=builtin")
            .set("config.memoryPromotion.url=https://judge.example"),
    );

    // Model-call signing is gone (adam ADR 0104): there is one coder image, a default render carries no signing
    // variable, volume or image, and a value that asked for signing is refused rather than ignored.
    let r = t.render(tagged());
    t.check(
        "by default no signing is rendered",
        r.lacks("TURN_SIGNING|TURN_VERIFY|turn-signing|RUN_CERT|coder-signed|turn-key"),
    );
    t.check(
        "the coder's image is the one repository",
        r.sts()
            .has(r#"image: "ghcr.io/vymalo/another-adam-rs/coder:sha-abc1234""#),
    );
    t.refused(
        "a turn key property is refused",
        bare().set("externalSecrets.properties.turnSigningKey=k"),
    );
    t.refused(
        "a verify set property is refused",
        bare().set("externalSecrets.properties.turnVerifyKeys=k"),
    );
    t.refused(
        "turnSigning values are refused",
        bare().set("turnSigning.keyId=vault:adam#v2"),
    );
    t.refused(
        "turnSigning.generate is refused",
        bare().set("turnSigning.generate.enabled=true"),
    );
    t.refused(
        "image.signedRepository is refused",
        bare().set("image.signedRepository=registry.example/coder-signed"),
    );
    t.refused(
        "a RUN_CERT_* variable in extraEnv is refused",
        bare().set("config.extraEnv.RUN_CERT_ISSUER=broker"),
    );
    t.refused(
        "a TURN_SIGNING_* variable in extraEnv is refused",
        bare().set("config.extraEnv.TURN_SIGNING_KEY_FILE=/k"),
    );
}
