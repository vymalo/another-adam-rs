//! The check of a call on /rpc (ADR 0108, ADR 0110) and the A2A bindings.

use super::*;

fn verify() -> Values {
    tagged()
        .set("verify.enabled=true")
        .set("config.a2aBindings={signed}")
        .set("verify.redisUrlSecret.name=idp-redis")
        .set("verify.redisUrlSecret.key=url")
        .string("verify.idpKey=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
}

pub fn run(t: &mut Sheet) {
    // The check of a call on /rpc (adam ADRs 0108 and 0110): off by default, so no render above moves. On, the URL is a secret
    // reference, the key and the mode are settings.

    // The A2A bindings are chosen (adam ADR 0108, amended 2026-12-06): none by default, so no render above has A2A_BINDINGS.
    let r = t.render(tagged());
    t.check(
        "a2aBindings: none by default, none rendered",
        r.lacks("A2A_BINDINGS"),
    );
    let r = t.render(tagged().set("config.a2aBindings={standard}"));
    t.check(
        "a2aBindings: standard alone is a setting",
        r.setting_is(Worker, "A2A_BINDINGS", "standard"),
    );
    t.refused(
        "a2aBindings: signed needs verify.enabled",
        tagged().set("config.a2aBindings={signed}"),
    );
    t.refused(
        "a2aBindings: verify.enabled needs signed",
        verify().set("config.a2aBindings={standard}"),
    );
    let r = t.render(verify().set("config.a2aBindings={signed,standard}"));
    t.check(
        "a2aBindings: signed and standard together are one list",
        r.setting_is(Worker, "A2A_BINDINGS", "signed,standard"),
    );
    let r = t.render(verify().set("config.a2aBindings={signed}"));
    t.check(
        "a2aBindings: signed alone with the verify settings",
        r.setting_is(Worker, "A2A_BINDINGS", "signed"),
    );
    t.refused(
        "a2aBindings: a word that is no binding is refused",
        tagged().set("config.a2aBindings={standard,rest}"),
    );
    t.refused(
        "a2aBindings: a binding twice is refused",
        tagged().set("config.a2aBindings={standard,standard}"),
    );
    t.refused(
        "a2aBindings: the old boolean is refused by name",
        tagged().set("config.a2aStandard=true"),
    );

    let r = t.render(tagged().set("verify.enabled=false"));
    t.check(
        "verify off: no VERIFY_ or IDENTITY_ setting is rendered",
        r.lacks("VERIFY_|IDENTITY_"),
    );
    let r = t.render(verify());
    t.check(
        "verify: the key is a setting",
        r.setting_is(
            Worker,
            "VERIFY_IDP_KEY",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ),
    );
    t.check(
        "verify: the URL stays in the environment, from the Secret",
        r.raw_doc("StatefulSet").has("^ +- name: VERIFY_REDIS_URL$"),
    );
    t.check("verify: the URL is never a literal", r.lacks("redis://"));
    let r = t.render(
        verify()
            .set("identity.mode=envelope")
            .set("identity.promptAudience=https://api.example.com"),
    );
    t.check(
        "verify: the identity mode is a setting",
        r.setting_is(Worker, "IDENTITY_MODE", "envelope"),
    );
    t.check(
        "verify: the prompt audience is a setting",
        r.setting_is(
            Worker,
            "IDENTITY_PROMPT_AUDIENCE",
            "https://api.example.com",
        ),
    );
    t.refused(
        "verify: the Secret is required",
        tagged()
            .set("verify.enabled=true")
            .string("verify.idpKey=AAAA"),
    );
    t.refused(
        "verify: the key is required",
        tagged()
            .set("verify.enabled=true")
            .set("verify.redisUrlSecret.name=a")
            .set("verify.redisUrlSecret.key=b"),
    );
    t.refused(
        "verify: a verify value without verify.enabled is refused",
        tagged().string("verify.idpKey=AAAA"),
    );
    t.refused(
        "verify: the envelope mode needs its audience",
        verify().set("identity.mode=envelope"),
    );
    t.refused(
        "verify: a mode that is not stamp or envelope is refused",
        verify().set("identity.mode=both"),
    );
}
