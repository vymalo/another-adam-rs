//! Tests of `MODEL_AUTH`, the CA file and the gateway URL.

use super::*;

#[test]
fn model_auth_device_signs_in_with_the_issuer_instead_of_the_key() {
    let mut vars = model_vars();
    vars.remove("MODEL_API_KEY");
    vars.insert("MODEL_AUTH", "device");
    vars.insert("MODEL_OAUTH_ISSUER", "https://id.example.test");
    vars.insert("MODEL_OAUTH_CLIENT_ID", "tools");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.device_grant.is_some());
    assert!(format!("{model:?}").contains("https://id.example.test"));
    // An empty key is accepted beside it; a key is not.
    vars.insert("MODEL_API_KEY", "");
    assert!(model_problems(&vars).1.is_empty());
    vars.insert("MODEL_API_KEY", "sk-secret");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(&problems, "MODEL_API_KEY and MODEL_AUTH=device"),
        "{problems:?}"
    );
    assert!(
        problems.iter().all(|p| !p.contains("sk-secret")),
        "{problems:?}"
    );
}

#[test]
fn model_auth_device_needs_an_issuer_and_a_client() {
    let mut vars = model_vars();
    vars.insert("MODEL_AUTH", "device");
    vars.remove("MODEL_API_KEY");
    let (model, problems) = model_problems(&vars);
    assert!(mentions(&problems, "MODEL_OAUTH_ISSUER"), "{problems:?}");
    assert!(mentions(&problems, "MODEL_OAUTH_CLIENT_ID"), "{problems:?}");
    assert!(
        !mentions(&problems, "MODEL_API_KEY"),
        "no key is asked for: {problems:?}"
    );
    assert!(model.device_grant.is_none());
    vars.insert("MODEL_OAUTH_CLIENT_ID", "tools");
    for bad in [
        "http://id.example.test",
        "id.example.test",
        "ftp://id.example.test",
    ] {
        vars.insert("MODEL_OAUTH_ISSUER", bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_OAUTH_ISSUER"),
            "{bad}: {problems:?}"
        );
    }
    vars.insert("MODEL_OAUTH_ISSUER", "http://127.0.0.1:9");
    assert!(
        model_problems(&vars).1.is_empty(),
        "loopback http is allowed"
    );
}

#[test]
fn model_auth_injector_sends_the_run_and_refuses_a_key() {
    let mut vars = model_vars();
    vars.remove("MODEL_API_KEY");
    vars.insert("MODEL_AUTH", "injector");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.injected_run);
    assert!(model.device_grant.is_none());
    model.client().expect("a usable client");
    vars.insert("MODEL_AUTH", "Injector");
    assert!(model_problems(&vars).0.injected_run);
    // An empty key is accepted beside it; a key is not, and the process exits 78.
    vars.insert("MODEL_API_KEY", "");
    assert!(model_problems(&vars).1.is_empty());
    vars.insert("MODEL_API_KEY", "sk-secret");
    let (_, problems) = model_problems(&vars);
    assert!(
        mentions(&problems, "MODEL_API_KEY and MODEL_AUTH=injector"),
        "{problems:?}"
    );
    assert!(
        problems.iter().all(|p| !p.contains("sk-secret")),
        "{problems:?}"
    );
    let error = ConfigError::check(problems).unwrap_err();
    assert_eq!(crate::exit_code(&error), 78);
    // A device-grant setting beside the injector is a contradiction, named, and exit 78.
    vars.insert("MODEL_API_KEY", "");
    for name in [
        "MODEL_OAUTH_ISSUER",
        "MODEL_OAUTH_CLIENT_ID",
        "MODEL_OAUTH_SCOPE",
    ] {
        let mut with = vars.clone();
        with.insert(name, "https://id.example.test");
        let (_, problems) = model_problems(&with);
        assert!(mentions(&problems, name), "{name}: {problems:?}");
        let error = ConfigError::check(problems).unwrap_err();
        assert_eq!(crate::exit_code(&error), 78);
    }
    // `key`, the default, is not the injector.
    vars.insert("MODEL_AUTH", "key");
    assert!(!model_problems(&vars).0.injected_run);
}

#[test]
fn model_ca_file_is_read_at_startup_and_a_bad_one_is_78() {
    let dir = std::env::temp_dir().join(format!("adam-service-ca-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../adam-model-openai/tests/fixtures/test-ca.pem");
    // `Vars` holds static strings: a test may leak three short ones.
    let ca_text: &'static str = ca.display().to_string().leak();
    let empty = dir.join("empty.pem");
    std::fs::write(&empty, "no certificate here").unwrap();
    let empty_text: &'static str = empty.display().to_string().leak();
    let missing_text: &'static str = dir.join("missing.pem").display().to_string().leak();

    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty() && model.ca_roots.is_none());
    vars.insert("MODEL_CA_FILE", ca_text);
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.ca_roots.as_ref().map(ExtraRoots::len), Some(1));
    assert!(format!("{model:?}").contains("ExtraRoots(1)"));
    model.client().expect("a client that trusts the CA");

    for (file, says) in [
        (empty_text, "no certificate"),
        (missing_text, "cannot be read"),
    ] {
        vars.insert("MODEL_CA_FILE", file);
        let (model, problems) = model_problems(&vars);
        assert!(model.ca_roots.is_none());
        assert!(mentions(&problems, "MODEL_CA_FILE"), "{problems:?}");
        assert!(problems[0].contains(says), "{problems:?}");
        let error = ConfigError::check(problems).unwrap_err();
        assert_eq!(crate::exit_code(&error), 78);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn model_auth_is_key_or_device() {
    let mut vars = model_vars();
    for ok in ["key", "KEY", "", " "] {
        vars.insert("MODEL_AUTH", ok);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{ok:?}: {problems:?}");
        assert!(model.device_grant.is_none());
    }
    vars.insert("MODEL_AUTH", "oauth");
    assert!(mentions(&model_problems(&vars).1, "MODEL_AUTH"));
}

#[test]
fn the_model_needs_a_url_an_alias_and_a_key_that_may_be_empty() {
    let mut vars: Vars = HashMap::from([
        ("MODEL_BASE_URL", "https://gw.example/v1"),
        ("MODEL_API_KEY", "sk-secret"),
        ("MODEL", "large"),
    ]);
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.base_url, "https://gw.example/v1");
    assert_eq!(model.alias, "large");
    assert!(!format!("{model:?}").contains("sk-secret"));
    // The gateway's address is kept in a secret by deployments: only its scheme and host print.
    assert!(format!("{model:?}").contains("https://gw.example"));
    assert!(!format!("{model:?}").contains("/v1"));
    model.client().expect("a usable client");

    // An empty key is allowed, an unset one is not.
    vars.insert("MODEL_API_KEY", "");
    assert!(model_problems(&vars).1.is_empty());
    vars.remove("MODEL_API_KEY");
    assert!(mentions(&model_problems(&vars).1, "MODEL_API_KEY"));
    let (_, problems) = model_problems(&HashMap::new());
    for name in ["MODEL_BASE_URL", "MODEL_API_KEY", "MODEL"] {
        assert!(
            mentions(&problems, name),
            "{name} missing from {problems:?}"
        );
    }
}

#[test]
fn a_gateway_that_is_not_a_url_is_a_client_error_with_the_invalid_class() {
    let vars: Vars = HashMap::from([
        ("MODEL_BASE_URL", "not a url"),
        ("MODEL_API_KEY", ""),
        ("MODEL", "large"),
    ]);
    let (model, problems) = model_problems(&vars);
    assert!(
        problems.is_empty(),
        "the URL is checked when the client is built"
    );
    let error = model.client().err().expect("not a URL");
    assert_eq!(error.class(), ErrorClass::Invalid);
}
