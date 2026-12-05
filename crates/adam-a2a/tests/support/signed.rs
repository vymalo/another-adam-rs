//! The signed wire in a test: an identity provider that seals records into an in-memory store, leaves that sign calls, and
//! people with prompt keys. The verifier is the real one (`adam-request-verify`) over `MemoryStore`.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_a2a::signed::{SigningTransport, client};
use adam_a2a::{IdentityMode, IdentityPolicy, RequestVerifier};
use adam_leaf::{Files, LeafHolder};
use adam_request_verify::cose::Key;
use adam_request_verify::ports::SystemClock;
use adam_request_verify::record::KeyRecord;
use adam_request_verify::sign::{Signer, prompt_binding, seal};
use adam_request_verify::testkit::MemoryStore;
use adam_request_verify::verify::{Limits, Verifier};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::leaf::TestLeaf;

/// The audience the people's devices signed for.
pub const AUDIENCE: &str = "https://api.example.test";
/// The name of the agent the envelopes are for.
pub const AGENT: &str = "echo-agent";

pub struct Idp {
    pair: Ed25519KeyPair,
    pub store: Arc<MemoryStore>,
}

pub fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

impl Idp {
    pub fn new() -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Self {
            pair: Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap(),
            store: MemoryStore::new(),
        }
    }

    pub fn verifier(&self) -> Arc<RequestVerifier> {
        let key = Key {
            ed25519: true,
            public: self.pair.public_key().as_ref().to_vec(),
        };
        Arc::new(RequestVerifier::new(Verifier::new(
            self.store.clone(),
            self.store.clone(),
            self.store.clone(),
            Arc::new(SystemClock),
            key,
            Limits::default(),
        )))
    }

    /// The identity rule of `mode`, for the agent [`AGENT`].
    pub fn policy(&self, mode: IdentityMode) -> IdentityPolicy {
        IdentityPolicy::new(mode, [AGENT], Some(AUDIENCE.to_owned()), self.verifier())
    }

    /// A leaf of `kind` for `sub` and `device`, with its record sealed into the store.
    pub async fn leaf(&self, kind: &str, sub: &str, device: &str) -> Arc<LeafHolder> {
        let leaf = TestLeaf::new();
        let dir = tempfile::tempdir().unwrap();
        let (chain, key) = leaf.write(dir.path(), -60, 3600);
        let holder = LeafHolder::new();
        holder.refresh(&Files::new(chain, key)).await.unwrap();
        let kid = holder.signer().unwrap().kid();
        let record = KeyRecord {
            key: leaf.verifying(),
            sub: sub.to_owned(),
            device: device.to_owned(),
            kind: kind.to_owned(),
            purpose: 3,
            issuer_class: 1,
            not_before: now() - 60,
            not_after: now() + 3600,
        };
        self.store.put(&kid, &seal(&self.pair, &kid, &record)).await;
        holder
    }

    /// A leaf that is not in the store: nobody sealed a record for it.
    pub async fn stranger(&self) -> Arc<LeafHolder> {
        let leaf = TestLeaf::new();
        let dir = tempfile::tempdir().unwrap();
        let (chain, key) = leaf.write(dir.path(), -60, 3600);
        let holder = LeafHolder::new();
        holder.refresh(&Files::new(chain, key)).await.unwrap();
        holder
    }

    /// A person with a prompt key of `kind` on a device.
    pub async fn person(&self, sub: &str, kind: &str) -> Person {
        let signer = Signer::generate(true);
        let record = signer.prompt_record(sub, "device-1", kind, now() - 60, now() + 3600);
        self.store
            .put(&signer.kid, &seal(&self.pair, &signer.kid, &record))
            .await;
        Person {
            sub: sub.to_owned(),
            signer,
        }
    }
}

pub struct Person {
    pub sub: String,
    pub signer: Signer,
}

fn sha(value: &Value) -> Vec<u8> {
    Sha256::digest(adam_a2a::canonicalize(value)).to_vec()
}

impl Person {
    /// The envelope and its binding for a message: `(user, binding)`, base64url.
    #[allow(clippy::too_many_arguments)]
    pub fn envelope(
        &self,
        audience: &str,
        agent: &str,
        thread: &str,
        message_id: &str,
        parts: &Value,
        props: &Value,
        iat: i64,
    ) -> (String, String) {
        use base64::Engine as _;
        let binding = prompt_binding(agent, &sha(parts), message_id, &sha(props), thread);
        let p = Sha256::digest(&binding);
        (
            self.signer.prompt_envelope(audience, &p, iat),
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(binding),
        )
    }
}

/// The generated client over a signing transport with `holder`'s leaf.
pub fn signing_client(
    base: &str,
    holder: Arc<LeafHolder>,
) -> adam_a2a::rpc::client::schema::client::Client {
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    client(
        format!("{base}/").parse().unwrap(),
        SigningTransport::new(holder, http),
    )
}
