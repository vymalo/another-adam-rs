//! The JSON Schema and the `config` helpers of `adam-agent` (ADR 0099, slice C3), over its table.
//! The committed schema is `docs/reference/adam-agent.config.schema.json`; regenerate it with
//! `ADAM_UPDATE_GOLDEN=1 cargo test -p adam-agent --test config_schema`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use adam_agent::config::{SCHEMA_URL, keys};
use adam_config::schema::{self, Options};
use adam_config::testkit;
use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn generated() -> Value {
    let page = std::fs::read_to_string(repo().join("docs/reference/environment.md")).unwrap();
    let meanings = testkit::reference_meanings(&page);
    schema::generate(
        keys(),
        &Options {
            id: SCHEMA_URL,
            title: "adam-agent configuration",
            describe: &|k| meanings.get(k.var).cloned(),
        },
    )
}

#[test]
fn the_committed_schema_equals_the_generated_one() {
    let path = repo().join("docs/reference/adam-agent.config.schema.json");
    testkit::assert_schema_golden(&path, &generated());
    let committed: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(committed["$id"], SCHEMA_URL);
}

#[test]
fn the_schema_agrees_with_the_loader_on_every_key() {
    testkit::assert_schema_agrees_with_the_loader(keys(), &generated());
}

#[test]
fn every_example_file_validates_against_the_schema() {
    let dir = repo().join("docs/reference/config-examples");
    testkit::assert_examples_are_valid(keys(), &generated(), &dir, "adam-agent.");
}

#[test]
fn config_print_redacts_every_secret_key() {
    testkit::assert_print_redacts_every_secret(keys());
}

#[test]
fn config_print_sources_names_the_layer() {
    testkit::assert_sources_name_the_layer(keys());
}

#[test]
fn emit_file_writes_references_not_values() {
    testkit::assert_emit_file_writes_references(keys(), SCHEMA_URL);
    testkit::assert_emit_file_escapes_a_literal_brace(keys());
}
