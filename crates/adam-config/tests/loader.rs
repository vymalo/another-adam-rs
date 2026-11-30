//! The cases ADR 0099 slice C1 must prove. No test reads the real process environment.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use adam_config::{ConfigErrors, Key, Kind, Layer, Loader, Problem, RefFileReason, Settings};
use adam_error::{Classify, ErrorClass};

const TABLE: &[Key] = &[
    Key::new("limits.max_processes", "MAX_PROCESSES", Kind::Int).default_value("4"),
    Key::new("limits.ratio", "RATIO", Kind::Float),
    Key::new("a2a.enabled", "A2A_ENABLED", Kind::Bool),
    Key::new("model.base_url", "MODEL_BASE_URL", Kind::String),
    Key::new("model.api_key", "MODEL_API_KEY", Kind::String).secret(),
    Key::new("model.extra_body", "MODEL_EXTRA_BODY", Kind::Json),
    Key::new("a2a.allowed_urls", "A2A_ALLOWED_URLS", Kind::List),
    Key::new("store.database_url", "DATABASE_URL", Kind::String).url_password(),
    Key::new("log.filter", "LOG_FILTER", Kind::String),
    Key::new("model.token", "MODEL_TOKEN", Kind::String)
        .secret()
        .allow_empty(),
];

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, text).unwrap();
    p
}

fn load_file(name: &str, text: &str, vars: &[(&str, &str)]) -> Result<Settings, ConfigErrors> {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), name, text);
    let e = env(vars);
    Loader::new(TABLE, &e)
        .config_flag(Some(p.to_str().unwrap()))
        .load()
}

fn yaml(text: &str, vars: &[(&str, &str)]) -> Result<Settings, ConfigErrors> {
    load_file("adam.yaml", text, vars)
}

fn problems(r: Result<Settings, ConfigErrors>) -> Vec<Problem> {
    r.expect_err("expected a configuration error")
        .problems()
        .to_vec()
}

#[test]
fn the_environment_beats_the_file_and_the_file_beats_the_default() {
    let s = yaml("limits:\n  ratio: 0.5\n", &[]).unwrap();
    assert_eq!(s.get("MAX_PROCESSES").as_deref(), Some("4"));
    assert_eq!(s.layer("MAX_PROCESSES"), Some(Layer::Default));
    assert_eq!(s.get("RATIO").as_deref(), Some("0.5"));
    assert_eq!(s.layer("RATIO"), Some(Layer::File));

    let s = yaml("limits:\n  max_processes: 8\n", &[("MAX_PROCESSES", "16")]).unwrap();
    assert_eq!(s.get("MAX_PROCESSES").as_deref(), Some("16"));
    assert_eq!(s.layer("MAX_PROCESSES"), Some(Layer::Env));

    let s = yaml("limits:\n  max_processes: 8\n", &[]).unwrap();
    assert_eq!(s.get("MAX_PROCESSES").as_deref(), Some("8"));
    assert_eq!(s.file_keys(), 1);
}

#[test]
fn a_flag_beats_the_environment() {
    let dir = tempfile::tempdir().unwrap();
    let good = write(dir.path(), "good.yaml", "log:\n  filter: from-flag\n");
    let other = write(dir.path(), "other.yaml", "log:\n  filter: from-env\n");
    let e = env(&[("ADAM_CONFIG", other.to_str().unwrap())]);
    let s = Loader::new(TABLE, &e)
        .config_flag(good.to_str())
        .load()
        .unwrap();
    assert_eq!(s.get("LOG_FILTER").as_deref(), Some("from-flag"));
    assert_eq!(s.file(), Some(good.as_path()));
    // And without the flag, ADAM_CONFIG names the file.
    let s = Loader::new(TABLE, &e).load().unwrap();
    assert_eq!(s.get("LOG_FILTER").as_deref(), Some("from-env"));
}

#[test]
fn a_blank_variable_does_not_hide_the_file() {
    for blank in ["", "   "] {
        let s = yaml("log:\n  filter: info\n", &[("LOG_FILTER", blank)]).unwrap();
        assert_eq!(s.get("LOG_FILTER").as_deref(), Some("info"));
        assert_eq!(s.layer("LOG_FILTER"), Some(Layer::File));
    }
    // A blank value with no file value is unset.
    let s = yaml("", &[("LOG_FILTER", "")]).unwrap();
    assert_eq!(s.get("LOG_FILTER"), None);
    // A key that may be empty keeps the empty variable.
    let s = yaml("", &[("MODEL_TOKEN", "")]).unwrap();
    assert_eq!(s.get("MODEL_TOKEN").as_deref(), Some(""));
}

#[test]
fn a_yaml_and_a_json_file_give_the_same_configuration() {
    let y = "limits:\n  max_processes: 8\n  ratio: 1.5\na2a:\n  enabled: true\n  allowed_urls:\n    - https://a.example/\n    - https://b.example/\nmodel:\n  base_url: https://m.example/v1\n  extra_body:\n    temperature: 0\nlog:\n  filter: debug\n";
    let j = r#"{"limits":{"max_processes":8,"ratio":1.5},"a2a":{"enabled":true,"allowed_urls":["https://a.example/","https://b.example/"]},"model":{"base_url":"https://m.example/v1","extra_body":{"temperature":0}},"log":{"filter":"debug"}}"#;
    let a = yaml(y, &[]).unwrap();
    let b = load_file("adam.json", j, &[]).unwrap();
    for k in TABLE {
        assert_eq!(a.get(k.var), b.get(k.var), "{}", k.var);
    }
    assert_eq!(
        a.get("A2A_ALLOWED_URLS").as_deref(),
        Some("https://a.example/,https://b.example/")
    );
    assert_eq!(a.get("A2A_ENABLED").as_deref(), Some("true"));
    assert_eq!(
        a.get("MODEL_EXTRA_BODY").as_deref(),
        Some(r#"{"temperature":0}"#)
    );
    // YAML 1.2: `no` is a string, not false.
    let p = problems(yaml("a2a:\n  enabled: no\n", &[]));
    assert!(matches!(p[0], Problem::WrongKind { .. }), "{p:?}");
}

#[test]
fn an_unknown_key_is_78_and_names_the_closest() {
    let err = yaml(
        "model:\n  base_ur: x\nlimits:\n  max_proceses: 3\nzzz_nothing_like_it_at_all: 1\n",
        &[],
    )
    .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid);
    let text = err.to_string();
    assert!(
        text.contains("model.base_ur") && text.contains("did you mean `model.base_url`"),
        "{text}"
    );
    assert!(
        text.contains("did you mean `limits.max_processes`"),
        "{text}"
    );
    // Every problem is listed, a key with no near neighbour names none.
    assert_eq!(err.problems().len(), 3);
    assert!(matches!(
        &err.problems()[2],
        Problem::UnknownKey { closest: None, .. }
    ));
}

#[test]
fn a_wrong_kind_is_78() {
    for (text, key) in [
        ("limits:\n  max_processes: many\n", "limits.max_processes"),
        ("limits:\n  max_processes: 1.5\n", "limits.max_processes"),
        ("a2a:\n  enabled: 1\n", "a2a.enabled"),
        ("model:\n  base_url: 7\n", "model.base_url"),
        ("a2a:\n  allowed_urls: not-a-list\n", "a2a.allowed_urls"),
        ("a2a:\n  allowed_urls: [[a]]\n", "a2a.allowed_urls"),
        ("limits: 5\n", "limits"),
    ] {
        let p = problems(yaml(text, &[]));
        assert!(
            p.iter().any(
                |p| matches!(p, Problem::WrongKind { key: k, .. } if k == key)
                    || matches!(p, Problem::UnknownKey { key: k, .. } if k == key)
            ),
            "{text}: {p:?}"
        );
        assert_eq!(p[0].class(), ErrorClass::Invalid);
    }
    // A list element with a comma cannot be carried.
    let p = problems(yaml("a2a:\n  allowed_urls: [\"a,b\"]\n", &[]));
    assert!(matches!(p[0], Problem::ListElementComma(_)));
}

#[test]
fn no_extension_match_is_78() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["adam.toml", "adam", "adam.yaml.bak"] {
        let p = write(dir.path(), name, "log:\n  filter: x\n");
        let e = env(&[]);
        let r = Loader::new(TABLE, &e).config_flag(p.to_str()).load();
        let p = problems(r);
        assert!(matches!(p[0], Problem::BadExtension(_)), "{name}: {p:?}");
    }
    for name in ["a.yaml", "a.yml", "a.json", "A.YAML"] {
        let body = if name.ends_with("json") || name.ends_with("JSON") {
            "{}"
        } else {
            ""
        };
        load_file(name, body, &[]).unwrap();
    }
}

#[test]
fn a_missing_explicit_path_is_78_and_a_missing_default_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.yaml");
    let e = env(&[]);
    let p = problems(Loader::new(TABLE, &e).config_flag(missing.to_str()).load());
    assert!(matches!(p[0], Problem::MissingFile(_)));
    let e2 = env(&[("ADAM_CONFIG", missing.to_str().unwrap())]);
    let p = problems(Loader::new(TABLE, &e2).load());
    assert!(matches!(p[0], Problem::MissingFile(_)));

    // The default path missing is no file.
    let s = Loader::new(TABLE, &e)
        .default_path(&missing)
        .load()
        .unwrap();
    assert_eq!(s.file(), None);
    // The default path present is read.
    let there = write(dir.path(), "there.yaml", "log:\n  filter: d\n");
    let s = Loader::new(TABLE, &e).default_path(&there).load().unwrap();
    assert_eq!(s.get("LOG_FILTER").as_deref(), Some("d"));
    // ADAM_CONFIG set and blank turns discovery off.
    let off = env(&[("ADAM_CONFIG", "")]);
    let s = Loader::new(TABLE, &off)
        .default_path(&there)
        .load()
        .unwrap();
    assert_eq!(s.file(), None);
    // `--config ""` is a mistake.
    let p = problems(Loader::new(TABLE, &e).config_flag(Some("")).load());
    assert!(matches!(p[0], Problem::EmptyConfigPath));
}

#[test]
fn a_file_over_1_mib_is_78() {
    let mut text = String::from("log:\n  filter: ");
    text.push_str(&"x".repeat(adam_config::MAX_FILE_BYTES));
    let p = problems(yaml(&text, &[]));
    assert!(matches!(p[0], Problem::FileTooLarge { .. }), "{p:?}");
    // Exactly at the bound is read.
    let head = "log:\n  filter: ";
    let ok = format!(
        "{head}{}",
        "x".repeat(adam_config::MAX_FILE_BYTES - head.len())
    );
    assert_eq!(ok.len(), adam_config::MAX_FILE_BYTES);
    yaml(&ok, &[]).unwrap();
}

#[test]
fn an_alias_bomb_is_refused() {
    // 28 levels, each two copies of the one before: 2^28 events if replayed, in a few hundred bytes.
    let mut text = String::from("x_anchors: &l0 [a, a]\n");
    for i in 1..28 {
        text.push_str(&format!("l{i}: &l{i} [*l{}, *l{}]\n", i - 1, i - 1));
    }
    assert!(text.len() < adam_config::MAX_FILE_BYTES);
    let started = std::time::Instant::now();
    let p = problems(yaml(&text, &[]));
    assert!(matches!(p[0], Problem::Syntax { .. }), "{p:?}");
    assert!(started.elapsed().as_secs() < 5, "refused slowly");
}

#[test]
fn a_var_reference_reads_the_environment() {
    let s = yaml(
        "model:\n  api_key: ${KEY}\n  base_url: https://${HOST}:${PORT:-443}/v1\n",
        &[("KEY", "sk-1"), ("HOST", "m.example")],
    )
    .unwrap();
    assert_eq!(s.get("MODEL_API_KEY").as_deref(), Some("sk-1"));
    assert_eq!(
        s.get("MODEL_BASE_URL").as_deref(),
        Some("https://m.example:443/v1")
    );
    // The environment still wins over the file's own reference.
    let s = yaml(
        "model:\n  api_key: ${KEY}\n",
        &[("KEY", "a"), ("MODEL_API_KEY", "b")],
    )
    .unwrap();
    assert_eq!(s.get("MODEL_API_KEY").as_deref(), Some("b"));
    // A reference may stand for a number.
    let s = yaml("limits:\n  max_processes: ${N}\n", &[("N", "12")]).unwrap();
    assert_eq!(s.get("MAX_PROCESSES").as_deref(), Some("12"));
    let p = problems(yaml("limits:\n  max_processes: ${N}\n", &[("N", "lots")]));
    assert!(matches!(p[0], Problem::BadValue { .. }));
}

#[test]
fn an_unset_or_blank_var_is_78() {
    for vars in [&[][..], &[("KEY", "")][..], &[("KEY", "  \n")][..]] {
        let p = problems(yaml("model:\n  api_key: ${KEY}\n", vars));
        assert!(
            matches!(&p[0], Problem::VarUnset { key, name } if key == "model.api_key" && name == "KEY"),
            "{p:?}"
        );
    }
    // A default stands in for an unset or blank variable in a plain key.
    let s = yaml("log:\n  filter: ${F:-warn}\n", &[("F", "")]).unwrap();
    assert_eq!(s.get("LOG_FILTER").as_deref(), Some("warn"));
    // A key that may be empty accepts a blank variable, not an unset one.
    let s = yaml("model:\n  token: ${T}\n", &[("T", "")]).unwrap();
    assert_eq!(s.get("MODEL_TOKEN").as_deref(), Some(""));
    assert!(matches!(
        problems(yaml("model:\n  token: ${T}\n", &[]))[0],
        Problem::VarUnset { .. }
    ));
}

#[test]
fn a_file_reference_is_trimmed_bounded_and_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let key = write(dir.path(), "key", "sk-from-file\n\n");
    let crlf = write(dir.path(), "crlf", "sk-crlf\r\n");
    let ok = format!("model:\n  api_key: ${{file:{}}}\n", key.display());
    assert_eq!(
        yaml(&ok, &[]).unwrap().get("MODEL_API_KEY").as_deref(),
        Some("sk-from-file")
    );
    let ok = format!("model:\n  api_key: Bearer ${{file:{}}}\n", crlf.display());
    assert_eq!(
        yaml(&ok, &[]).unwrap().get("MODEL_API_KEY").as_deref(),
        Some("Bearer sk-crlf")
    );

    let big = write(
        dir.path(),
        "big",
        &"k".repeat(adam_config::MAX_REF_FILE_BYTES),
    );
    let ok = format!("model:\n  api_key: ${{file:{}}}\n", big.display());
    assert_eq!(
        yaml(&ok, &[])
            .unwrap()
            .get("MODEL_API_KEY")
            .map(|s| s.len()),
        Some(adam_config::MAX_REF_FILE_BYTES)
    );
    let over = write(
        dir.path(),
        "over",
        &"k".repeat(adam_config::MAX_REF_FILE_BYTES + 1),
    );
    let p = problems(yaml(
        &format!("model:\n  api_key: ${{file:{}}}\n", over.display()),
        &[],
    ));
    assert!(matches!(
        &p[0],
        Problem::ReferenceFile {
            reason: RefFileReason::TooLarge,
            ..
        }
    ));

    let bad = dir.path().join("bad");
    fs::write(&bad, [0xff, 0xfe, 0x41]).unwrap();
    let p = problems(yaml(
        &format!("model:\n  api_key: ${{file:{}}}\n", bad.display()),
        &[],
    ));
    assert!(matches!(
        &p[0],
        Problem::ReferenceFile {
            reason: RefFileReason::NotUtf8,
            ..
        }
    ));

    let p = problems(yaml("model:\n  api_key: ${file:relative/key}\n", &[]));
    assert!(matches!(
        &p[0],
        Problem::ReferenceFile {
            reason: RefFileReason::NotAbsolute,
            ..
        }
    ));
}

#[test]
fn a_missing_or_empty_file_reference_is_78() {
    let dir = tempfile::tempdir().unwrap();
    let empty = write(dir.path(), "empty", "\n\n");
    let missing = dir.path().join("missing");
    let p = problems(yaml(
        &format!("model:\n  api_key: ${{file:{}}}\n", empty.display()),
        &[],
    ));
    assert!(matches!(
        &p[0],
        Problem::ReferenceFile {
            reason: RefFileReason::Empty,
            ..
        }
    ));
    let p = problems(yaml(
        &format!("model:\n  api_key: ${{file:{}}}\n", missing.display()),
        &[],
    ));
    assert!(matches!(
        &p[0],
        Problem::ReferenceFile {
            reason: RefFileReason::Unreadable,
            ..
        }
    ));
    // A directory is unreadable, not a value.
    let p = problems(yaml(
        &format!("model:\n  api_key: ${{file:{}}}\n", dir.path().display()),
        &[],
    ));
    assert!(matches!(
        &p[0],
        Problem::ReferenceFile {
            reason: RefFileReason::Unreadable,
            ..
        }
    ));
    // A key that may be empty takes an empty file.
    let s = yaml(
        &format!("model:\n  token: ${{file:{}}}\n", empty.display()),
        &[],
    )
    .unwrap();
    assert_eq!(s.get("MODEL_TOKEN").as_deref(), Some(""));
}

#[test]
fn a_default_is_refused_in_a_secret_key() {
    let p = problems(yaml(
        "model:\n  api_key: ${KEY:-fallback}\n",
        &[("KEY", "set")],
    ));
    assert!(matches!(&p[0], Problem::DefaultInSecret(k) if k == "model.api_key"));
    assert!(!p[0].to_string().contains("fallback"));
    let p = problems(yaml(
        "store:\n  database_url: postgres://u:${PW:-hunter2}@db/x\n",
        &[],
    ));
    assert!(matches!(&p[0], Problem::DefaultInSecret(_)), "{p:?}");
}

#[test]
fn a_literal_in_a_secret_key_is_78_and_never_printed() {
    for text in [
        "model:\n  api_key: sk-live-VERYSECRET\n",
        "model:\n  api_key: \"$$${NOT_A_REF}sk-live-VERYSECRET\"\n",
        "store:\n  database_url: postgres://app:VERYSECRET@db/x\n",
        "store:\n  database_url: postgres://db/x?password=VERYSECRET\n",
        "store:\n  database_url: postgres://app:VERYSECRET@db/x?password=${PW}\n",
    ] {
        let err = yaml(text, &[("PW", "x")]).unwrap_err();
        assert!(
            matches!(err.problems()[0], Problem::LiteralSecret(_)),
            "{text}: {err}"
        );
        assert_eq!(err.class(), ErrorClass::Invalid);
        assert!(!format!("{err} {err:?}").contains("VERYSECRET"), "{text}");
    }
    // A number is the wrong kind, still never printed.
    let err = yaml("model:\n  api_key: 123456789\n", &[]).unwrap_err();
    assert!(!format!("{err}").contains("123456789"));
}

#[test]
fn a_url_without_credentials_may_be_literal() {
    for url in [
        "postgres://db.example:5432/adam",
        "postgres://app@db.example/adam",
        "postgres://app:${PW}@db.example/adam",
        "postgres://app@db.example/adam?sslmode=require&password=${file:/nonexistent-is-checked-later}",
    ] {
        let r = yaml(
            &format!("store:\n  database_url: \"{url}\"\n"),
            &[("PW", "p")],
        );
        if url.contains("nonexistent") {
            // A reference in the password position is allowed; the file is read, and is missing.
            assert!(matches!(problems(r)[0], Problem::ReferenceFile { .. }));
        } else {
            r.unwrap();
        }
    }
    let s = yaml(
        "store:\n  database_url: postgres://app:${PW}@db/x\n",
        &[("PW", "p@ss")],
    )
    .unwrap();
    assert_eq!(
        s.get("DATABASE_URL").as_deref(),
        Some("postgres://app:p@ss@db/x")
    );
}

#[test]
fn dollar_dollar_brace_is_a_literal_brace() {
    let s = yaml("log:\n  filter: \"a$${B}c $$ $ ${X}\"\n", &[("X", "x")]).unwrap();
    assert_eq!(s.get("LOG_FILTER").as_deref(), Some("a${B}c $$ $ x"));
    // The literal alone in a secret key is still a literal.
    let p = problems(yaml("model:\n  api_key: \"$${KEY}\"\n", &[("KEY", "k")]));
    assert!(matches!(p[0], Problem::LiteralSecret(_)));
}

#[test]
fn a_malformed_brace_is_78() {
    for bad in [
        "${",
        "a ${UNCLOSED",
        "${}",
        "${1BAD}",
        "${A B}",
        "${A:=x}",
        "${-x}",
    ] {
        let p = problems(yaml(&format!("log:\n  filter: \"{bad}\"\n"), &[("A", "a")]));
        assert!(
            matches!(&p[0], Problem::Malformed { key, .. } if key == "log.filter"),
            "{bad}: {p:?}"
        );
    }
}

#[test]
fn a_substituted_value_is_not_scanned_again() {
    let s = yaml(
        "log:\n  filter: \"${A}\"\nmodel:\n  api_key: ${B}\n",
        &[("A", "${B}"), ("B", "$${A} ${")],
    )
    .unwrap();
    assert_eq!(s.get("LOG_FILTER").as_deref(), Some("${B}"));
    assert_eq!(s.get("MODEL_API_KEY").as_deref(), Some("$${A} ${"));
}

#[test]
fn no_resolved_secret_is_in_debug_or_the_error() {
    let dir = tempfile::tempdir().unwrap();
    let f = write(dir.path(), "k", "FILESECRET\n");
    let text = format!(
        "model:\n  api_key: ${{KEY}}\n  base_url: https://${{HOST}}/\nlog:\n  filter: ${{file:{}}}\n",
        f.display()
    );
    let s = yaml(&text, &[("KEY", "ENVSECRET"), ("HOST", "HOSTSECRET")]).unwrap();
    let dbg = format!("{s:?}");
    for secret in ["ENVSECRET", "HOSTSECRET", "FILESECRET"] {
        assert!(!dbg.contains(secret), "{dbg}");
    }
    assert!(dbg.contains("<redacted>"));
    // A secret that arrives by the environment is redacted too.
    let s = yaml("", &[("MODEL_API_KEY", "ENVSECRET2")]).unwrap();
    assert!(!format!("{s:?}").contains("ENVSECRET2"));
    // The parsers still get the value.
    assert_eq!(s.get("MODEL_API_KEY").as_deref(), Some("ENVSECRET2"));
    // An error never carries a value: a bad file whose text holds a secret.
    let err = yaml("model:\n  api_key: [SECRETINFILE\n", &[]).unwrap_err();
    assert!(!format!("{err}{err:?}").contains("SECRETINFILE"));
    let err = yaml(
        "model:\n  api_key: ${NOPE}\n  base_url: 12\n",
        &[("KEY", "ENVSECRET")],
    )
    .unwrap_err();
    assert!(!format!("{err}{err:?}").contains("ENVSECRET"));
}

#[test]
fn a_document_must_be_a_mapping_and_duplicates_are_refused() {
    let p = problems(yaml("- a\n- b\n", &[]));
    assert!(matches!(p[0], Problem::NotAMapping(_)));
    let p = problems(yaml("log:\n  filter: a\nlog:\n  filter: b\n", &[]));
    assert!(matches!(p[0], Problem::Syntax { .. }));
    let p = problems(yaml("log.filter: a\nlog:\n  filter: b\n", &[]));
    assert!(matches!(p[0], Problem::DuplicateKey(_)), "{p:?}");
    // Merge keys and unknown tags are refused.
    assert!(matches!(
        problems(yaml("a: &a {x: 1}\nb:\n  <<: *a\n", &[]))[0],
        Problem::Syntax { .. }
    ));
    assert!(matches!(
        problems(yaml("log:\n  filter: !custom a\n", &[]))[0],
        Problem::Syntax { .. }
    ));
}

#[test]
fn a_schema_key_names_the_schema_and_sets_nothing() {
    let s = load_file(
        "adam.json",
        r#"{"$schema": "https://example.invalid/s.json", "limits": {"max_processes": 2}}"#,
        &[],
    )
    .unwrap();
    assert_eq!(s.file_keys(), 1);
    assert_eq!(s.get("MAX_PROCESSES").as_deref(), Some("2"));
    // Only a string is a schema name.
    assert!(load_file("adam.json", r#"{"$schema": 3}"#, &[]).is_err());
}

#[test]
fn a_value_from_a_reference_is_held_as_a_secret() {
    let s = yaml(
        "model:\n  base_url: \"${FROM_ENV}\"\n  api_key: \"${KEY}\"\n",
        &[("FROM_ENV", "https://x.example"), ("KEY", "k")],
    )
    .unwrap();
    assert!(
        s.is_secret("MODEL_BASE_URL"),
        "a resolved reference is never printed"
    );
    assert!(s.is_secret("MODEL_API_KEY"));
    assert!(!s.is_secret("MAX_PROCESSES"));
}
