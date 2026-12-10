//! The tests of this module, by concern.

use adam_cell::Cell;
use std::collections::HashMap;

use secrecy::ExposeSecret;

use super::*;

type Vars = HashMap<&'static str, &'static str>;

fn full() -> Vars {
    HashMap::from([
        ("DATABASE_URL", "postgres://u:hunter2@db/adam"),
        ("A2A_BEARER_TOKENS", "one, two ,,"),
        ("PUBLIC_URL", "http://agent.svc:8080/"),
    ])
}

fn with_role(role: &'static str) -> Vars {
    let mut vars = full();
    vars.insert("ROLE", role);
    vars
}

fn lookup(vars: &Vars) -> impl Fn(&str) -> Option<String> + '_ {
    |k| vars.get(k).map(|v| (*v).to_owned())
}

fn parse(vars: &Vars) -> Result<ServiceConfig, ConfigError> {
    let mut problems = Vec::new();
    let config = ServiceConfig::parse(&lookup(vars), &mut problems);
    ConfigError::check(problems).map(|()| config)
}

fn problems_of(vars: &Vars) -> Vec<String> {
    parse(vars).unwrap_err().problems
}

fn mentions(problems: &[String], name: &str) -> bool {
    problems.iter().any(|p| p.starts_with(name))
}

fn model_problems(vars: &Vars) -> (ModelConfig, Vec<String>) {
    let mut problems = Vec::new();
    let model = ModelConfig::parse(&lookup(vars), &mut problems);
    (model, problems)
}

/// The parser on `vars` exactly as given, for the tests about the signing rules themselves.
fn model_problems_raw(vars: &Vars) -> Vec<String> {
    let mut problems = Vec::new();
    let _ = ModelConfig::parse(&lookup(vars), &mut problems);
    problems
}

fn model_vars() -> Vars {
    HashMap::from([
        ("MODEL_BASE_URL", "https://gw.example/v1"),
        ("MODEL_API_KEY", "sk-secret"),
        ("MODEL", "large"),
    ])
}

/// The `warn`-and-above logs of the current thread while `f` runs.
fn warnings_of<T>(f: impl FnOnce() -> T) -> (T, String) {
    #[derive(Clone, Default)]
    struct Sink(std::sync::Arc<Cell<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.with(|state| state.extend_from_slice(buf));
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Sink {
        type Writer = Sink;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }
    let sink = Sink::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(sink.clone())
        .with_max_level(tracing::Level::WARN)
        .with_ansi(false)
        .finish();
    let out = tracing::subscriber::with_default(subscriber, f);
    let logs = String::from_utf8_lossy(&sink.0.get()).into_owned();
    (out, logs)
}

mod a2a;
mod activity;
mod alias_labels;
mod auth;
#[cfg(feature = "mcp")]
mod mcp;
mod modalities;
mod model;
mod service;
mod urgency;
