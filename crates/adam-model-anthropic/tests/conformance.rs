//! The Messages client against the shared wire suite (`adam-model-testkit`, ADR 0097): what every
//! `ModelClient` of adam must do, said in this wire's dialect. No network: a local mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_model::DynModel;
use adam_model_anthropic::{AnthropicClient, AnthropicConfig};
use adam_model_testkit::{Answer, Reply, WireFixture};
use secrecy::SecretString;

struct Messages;

fn messages() -> Messages {
    Messages
}

impl WireFixture for Messages {
    fn client(&self, base_url: &str) -> DynModel {
        let config = AnthropicConfig::new(base_url, SecretString::from("key-conformance"));
        Arc::new(AnthropicClient::new(config).unwrap())
    }

    fn endpoint_path(&self) -> &str {
        "/messages"
    }

    fn completion(&self, answer: &Answer) -> Reply {
        common::render_completion(answer)
    }

    fn stream(&self, answer: &Answer) -> Reply {
        common::render_stream(answer)
    }
}

adam_model_testkit::model_client_conformance!(messages);
