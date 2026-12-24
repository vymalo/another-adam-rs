//! How the workers authenticate to the model (`config.modelAuth`, ADR 0067).

use super::*;

/// The device grant needs its issuer and its client; the chart refuses the value without them.
fn device() -> Values {
    tagged()
        .set("config.modelAuth=device")
        .string("config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example")
        .string("config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder")
}

pub fn run(t: &mut Sheet) {
    // MODEL_AUTH (ADR 0067): how the workers authenticate to the model. Empty by default (nothing is rendered and
    // the binary's own default, `key`, applies), so the golden above does not move; `key`, `device` or `injector`
    // render the word on the roles that run workers. `injector` sends X-Run-Id and no Authorization, for an
    // injector in front of the model that adds the run's credential.
    // The device grant needs its issuer and client; the chart refuses the value without them.
    let r = t.render(tagged());
    t.check(
        "modelAuth unset: no MODEL_AUTH is rendered (the binary's default is key)",
        r.lacks("MODEL_AUTH"),
    );
    t.check(
        "modelAuth unset: the render equals the golden",
        r.is_golden("combined"),
    );
    for auth in ["key", "injector"] {
        let r = t.render(tagged().set(&format!("config.modelAuth={auth}")));
        t.check(
            &format!("modelAuth={auth}: the worker gets MODEL_AUTH={auth}"),
            r.sts().env_is("MODEL_AUTH", auth),
        );
        t.check(
            &format!("modelAuth={auth}: ... once"),
            r.count("name: MODEL_AUTH$") == 1,
        );
        t.check(
            &format!("modelAuth={auth}: ... as a plain value, not a secret"),
            r.doc("ExternalSecret").lacks("MODEL_AUTH"),
        );
    }
    let r = t.render(device());
    t.check(
        "modelAuth=device: the worker gets MODEL_AUTH=device",
        r.sts().env_is("MODEL_AUTH", "device"),
    );
    t.check(
        "modelAuth=device: ... once",
        r.count("name: MODEL_AUTH$") == 1,
    );
    t.check(
        "modelAuth=device: ... as a plain value, not a secret",
        r.doc("ExternalSecret").lacks("MODEL_AUTH"),
    );
    let r = t.render(device());
    t.check("modelAuth=device: the ExternalSecret still creates MODEL_API_KEY (its value must be empty)", r.doc("ExternalSecret").has("^    - secretKey: MODEL_API_KEY$"));
    let r = t.render(tagged().set("config.modelAuth=injector"));
    t.check("modelAuth=injector: the ExternalSecret still creates MODEL_API_KEY (its value must be empty)", r.doc("ExternalSecret").has("^    - secretKey: MODEL_API_KEY$"));
    let r = t.render(tagged().string("config.modelAuth= Injector "));
    t.check(
        "modelAuth is trimmed and case-folded before rendering (the binary does not trim)",
        r.sts().env_is("MODEL_AUTH", "injector"),
    );
    let r = t.render(
        tagged()
            .set("config.modelAuth=injector")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane runs no model: no MODEL_AUTH",
        r.lacks("MODEL_AUTH"),
    );
    let r = t.render(
        tagged()
            .set("config.modelAuth=injector")
            .set("topology=split"),
    );
    t.check(
        "split: the worker has MODEL_AUTH",
        r.sts().has("name: MODEL_AUTH$"),
    );
    t.check(
        "split: the front has none",
        r.doc("Deployment").lacks("MODEL_AUTH"),
    );
    let r = t.render(tagged().set("config.modelAuth=injector"));
    t.check(
        "injector: MODEL_API_KEY stays a secret reference (the chart cannot read its value)",
        r.sts().has("name: MODEL_API_KEY$"),
    );
    t.check(
        "injector: no MODEL_CA_FILE is mounted (ADR 0067 decision 9 is a later slice)",
        r.lacks("MODEL_CA_FILE|model-ca|ca-file"),
    );
    t.check(
        "injector: still no Secret object in the render",
        r.lacks("^kind: Secret$"),
    );
    for bad in ["bogus", "oauth", "true", "false", "0", "null"] {
        t.refused(
            &format!("modelAuth {bad} is refused"),
            tagged().set(&format!("config.modelAuth={bad}")),
        );
    }
    let e = t.error(tagged().set("config.modelAuth=bogus"));
    t.check(
        "... the error names the value and the accepted words",
        e.has(r#"must be key, device, injector or leaf.*"bogus""#),
    );
    for bad in ["false", "0", "null"] {
        let e = t.error(tagged().set(&format!("config.modelAuth={bad}")));
        t.check(
            &format!("modelAuth {bad} is not a string, and the error says so"),
            e.has("must be a string"),
        );
    }
    let r = t.render(tagged().set("config.modelAuth="));
    t.check(
        "an empty modelAuth is the unset default",
        r.lacks("MODEL_AUTH"),
    );
    t.refused(
        "device without the OAuth variables is refused (the worker would exit 78)",
        tagged().set("config.modelAuth=device"),
    );
    let e = t.error(tagged().set("config.modelAuth=device"));
    t.check(
        "... the error names MODEL_OAUTH_ISSUER and exit 78",
        e.has("MODEL_OAUTH_ISSUER.*exit 78"),
    );
    t.refused(
        "device without the client ID is refused",
        tagged()
            .set("config.modelAuth=device")
            .string("config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example"),
    );
    t.refused(
        "device without the issuer is refused",
        tagged()
            .set("config.modelAuth=device")
            .string("config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder"),
    );
    t.refused(
        "device with a blank MODEL_OAUTH_ISSUER is refused (it trims to unset)",
        tagged()
            .set("config.modelAuth=device")
            .string("config.extraEnv.MODEL_OAUTH_ISSUER=")
            .string("config.extraEnv.MODEL_OAUTH_CLIENT_ID=coder"),
    );
    t.refused(
        "device with a blank MODEL_OAUTH_CLIENT_ID is refused",
        tagged()
            .set("config.modelAuth=device")
            .string("config.extraEnv.MODEL_OAUTH_ISSUER=https://issuer.example")
            .string("config.extraEnv.MODEL_OAUTH_CLIENT_ID="),
    );
    let r = t.render(
        tagged()
            .set("config.modelAuth=device")
            .set("config.role=control-plane"),
    );
    t.check(
        "a control plane with device needs no OAuth variable (it renders no model)",
        r.lacks("MODEL_AUTH"),
    );
    let r = t.render(
        tagged()
            .set("config.modelAuth=injector")
            .set("config.role=control-plane")
            .string("config.extraEnv.MODEL_OAUTH_SCOPE=offline_access"),
    );
    t.check("a control plane with injector and MODEL_OAUTH_SCOPE renders (the refusal is for the workers)", r.lacks("MODEL_AUTH"));
    for name in [
        "MODEL_OAUTH_ISSUER",
        "MODEL_OAUTH_CLIENT_ID",
        "MODEL_OAUTH_SCOPE",
    ] {
        t.refused(
            &format!("injector with {name} in extraEnv is refused (the worker would exit 78)"),
            tagged()
                .set("config.modelAuth=injector")
                .string(&format!("config.extraEnv.{name}=x")),
        );
    }
    let e = t.error(
        tagged()
            .set("config.modelAuth=injector")
            .string("config.extraEnv.MODEL_OAUTH_SCOPE=offline_access"),
    );
    t.check(
        "... the error names the variable and exit 78",
        e.has("MODEL_OAUTH_SCOPE.*exit 78"),
    );
    t.refused(
        "modelAuth and extraEnv MODEL_AUTH together are refused",
        tagged()
            .set("config.modelAuth=injector")
            .string("config.extraEnv.MODEL_AUTH=injector"),
    );
    let e = t.error(
        tagged()
            .set("config.modelAuth=injector")
            .string("config.extraEnv.MODEL_AUTH=injector"),
    );
    t.check(
        "... the error names both",
        e.has("config.modelAuth is set and config.extraEnv sets MODEL_AUTH"),
    );
    t.renders(
        "modelAuth unset with extraEnv MODEL_AUTH is the deployment's own business",
        tagged().string("config.extraEnv.MODEL_AUTH=injector"),
    );
    t.refused(
        "injector still needs the property name (its value, not the property, is what is empty)",
        tagged()
            .set("config.modelAuth=injector")
            .set("externalSecrets.properties.modelApiKey=null"),
    );
    let r = t.render(
        tagged()
            .set("config.modelAuth=injector")
            .set("externalSecrets.enabled=false"),
    );
    t.check(
        "injector without the ExternalSecret: MODEL_AUTH is there",
        r.sts().has("name: MODEL_AUTH$"),
    );
    t.check("... and no MODEL_API_KEY", r.lacks("MODEL_API_KEY"));
}
