//! For tests of a crate that builds on this one: a key source held in memory, a clock a test
//! moves and a minter of assertions. Not for a binary (feature `testkit`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use adam_cell::Cell;
use adam_core::turn::{KeyId, KeySet, PublicKey};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer as _, SigningKey};
use jiff::Timestamp;

use crate::assertion::{Claims, TYP};
use crate::keys::{Clock, KeySource, KeySourceError};

/// A key source that answers with a set held in memory, counts its fetches and can be made to fail.
#[derive(Debug, Default)]
pub struct StaticKeys {
    set: Cell<KeySet>,
    fetches: AtomicUsize,
    down: AtomicBool,
}

impl StaticKeys {
    /// A source that publishes `set`.
    pub fn new(set: KeySet) -> Self {
        Self {
            set: Cell::new(set),
            ..Self::default()
        }
    }

    /// Publish `set` from the next fetch on.
    pub fn publish(&self, set: KeySet) {
        self.set.set(set);
    }

    /// Make every fetch fail (`true`) or succeed again (`false`).
    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// How many times the source was asked.
    pub fn fetches(&self) -> usize {
        self.fetches.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl KeySource for StaticKeys {
    async fn fetch(&self) -> Result<KeySet, KeySourceError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        if self.down.load(Ordering::SeqCst) {
            return Err(KeySourceError::Unreachable);
        }
        Ok(self.set.get())
    }
}

/// A clock a test sets and moves.
#[derive(Debug)]
pub struct ManualClock(Cell<Timestamp>);

impl ManualClock {
    /// A clock at `unix` seconds.
    ///
    /// # Panics
    ///
    /// When `unix` is out of range of a timestamp.
    #[allow(clippy::expect_used)]
    pub fn at(unix: i64) -> Arc<Self> {
        Arc::new(Self(Cell::new(
            Timestamp::from_second(unix).expect("a timestamp in range"),
        )))
    }

    /// Move the clock forward by `seconds`.
    ///
    /// # Panics
    ///
    /// When the result is out of range of a timestamp.
    #[allow(clippy::expect_used)]
    pub fn advance(&self, seconds: i64) {
        self.0.with(|now| {
            *now = Timestamp::from_second(now.as_second() + seconds).expect("a timestamp in range");
        });
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        self.0.get()
    }
}

/// Signs assertions with one Ed25519 key, as the orchestrator does, and lists its public key.
pub struct Minter {
    kid: String,
    key: SigningKey,
}

impl std::fmt::Debug for Minter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Minter")
            .field("kid", &self.kid)
            .finish_non_exhaustive()
    }
}

impl Minter {
    /// A minter for the key of `seed`, named `kid`.
    pub fn new(kid: &str, seed: [u8; 32]) -> Self {
        Self {
            kid: kid.to_owned(),
            key: SigningKey::from_bytes(&seed),
        }
    }

    /// The key set that holds this key (and no other).
    ///
    /// # Panics
    ///
    /// When `kid` is not a key id.
    #[allow(clippy::expect_used)]
    pub fn key_set(&self) -> KeySet {
        let mut set = KeySet::new();
        self.add_to(&mut set);
        set
    }

    /// Add this key to `set`.
    ///
    /// # Panics
    ///
    /// When `kid` is not a key id, or `set` holds another key under it.
    #[allow(clippy::expect_used)]
    pub fn add_to(&self, set: &mut KeySet) {
        let public = PublicKey::from_bytes(&self.key.verifying_key().to_bytes())
            .expect("a usable public key");
        set.insert(KeyId::new(self.kid.as_str()).expect("a key id"), public)
            .expect("no other key under the id");
    }

    /// The assertion of `claims`, as the orchestrator writes it.
    ///
    /// # Panics
    ///
    /// When `claims` cannot be written as JSON, which they always can.
    #[allow(clippy::expect_used)]
    pub fn mint(&self, claims: &Claims) -> String {
        let header = format!(r#"{{"alg":"EdDSA","typ":"{TYP}","kid":"{}"}}"#, self.kid);
        let body = serde_json::to_vec(claims).expect("claims are JSON");
        self.sign_parts(header.as_bytes(), &body)
    }

    /// An assertion with the header and the claims exactly as given, signed with this key: for
    /// the tests of what a header or a claim may not be.
    pub fn sign_parts(&self, header: &[u8], claims: &[u8]) -> String {
        let mut token = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header),
            URL_SAFE_NO_PAD.encode(claims)
        );
        let signature = self.key.sign(token.as_bytes());
        token.push('.');
        token.push_str(&URL_SAFE_NO_PAD.encode(signature.to_bytes()));
        token
    }
}

/// Claims for the main caller, a job and a thread, valid from `iat` for `ttl` seconds.
pub fn claims(iss: &str, aud: &str, sub: &str, thr: &str, jti: &str, iat: i64, ttl: i64) -> Claims {
    Claims {
        iss: iss.to_owned(),
        aud: aud.to_owned(),
        sub: sub.to_owned(),
        thr: thr.to_owned(),
        job: 1,
        caller: "main".to_owned(),
        depth: 0,
        jti: jti.to_owned(),
        iat,
        exp: iat + ttl,
        links: None,
    }
}
