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

use crate::access::{Lease, LeaseError, LeaseSource, Need, RepoAccess, RepoAccessError, Ticket};
use crate::assertion::{Claims, TYP};
use crate::keys::{Clock, KeySource, KeySourceError};
use secrecy::{ExposeSecret as _, SecretString};
use std::collections::HashMap;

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
        project: None,
        memory: None,
    }
}

/// A ticket for the assertion text `assertion` of `sub`'s message in `thread`, good until the
/// unix second `expires_at`: what [`PersonGate::read_with_ticket`](crate::PersonGate::read_with_ticket)
/// returns, for a test that does not mint an assertion.
pub fn ticket(sub: &str, thread: &str, expires_at: i64, assertion: &str) -> Ticket {
    Ticket {
        sub: sub.to_owned(),
        thread: thread.to_owned(),
        expires_at,
        assertion: SecretString::from(assertion.to_owned()),
    }
}

/// A lease source that hands out one token, counts its calls and can be made to refuse.
#[derive(Debug)]
pub struct StaticLeases {
    token: String,
    lives: i64,
    clock: Arc<ManualClock>,
    refusal: Cell<Option<LeaseError>>,
    asked: Cell<Vec<(String, String)>>,
}

impl StaticLeases {
    /// A source of `token`, each lease lasting `lives` seconds from `clock`'s now.
    pub fn new(token: &str, lives: i64, clock: Arc<ManualClock>) -> Self {
        Self {
            token: token.to_owned(),
            lives,
            clock,
            refusal: Cell::new(None),
            asked: Cell::new(Vec::new()),
        }
    }

    /// Refuse every lease with `error` (`Some`), or hand tokens out again (`None`).
    pub fn refuse_with(&self, error: Option<LeaseError>) {
        self.refusal.set(error);
    }

    /// The `(thread, assertion)` of each lease asked for, in order.
    pub fn asked(&self) -> Vec<(String, String)> {
        self.asked.get()
    }
}

#[async_trait]
impl LeaseSource for StaticLeases {
    async fn redeem(&self, thread: &str, assertion: &SecretString) -> Result<Lease, LeaseError> {
        self.asked.with(|asked| {
            asked.push((thread.to_owned(), assertion.expose_secret().to_owned()));
        });
        if let Some(error) = self.refusal.get() {
            return Err(error);
        }
        let ends = self.clock.now().as_second() + self.lives;
        Ok(Lease::new(
            SecretString::from(self.token.clone()),
            Timestamp::from_second(ends).unwrap_or(Timestamp::MAX),
        ))
    }
}

/// A code host that knows which repositories the holder of one token may read and write, counts the
/// questions and can be made to fail. A repository it does not list is one the person cannot see.
#[derive(Debug, Default)]
pub struct StaticRepos {
    /// `owner/name` to (may read, may write), for the token this host knows.
    repos: Cell<HashMap<String, (bool, bool)>>,
    token: String,
    down: AtomicBool,
    asked: Cell<Vec<String>>,
}

impl StaticRepos {
    /// A host that answers for the holder of `token` only; any other token is rejected.
    pub fn new(token: &str) -> Self {
        Self {
            token: token.to_owned(),
            ..Self::default()
        }
    }

    /// List `owner/name` with what the person may do on it.
    pub fn list(&self, owner: &str, name: &str, read: bool, write: bool) {
        self.repos
            .with(|repos| repos.insert(format!("{owner}/{name}"), (read, write)));
    }

    /// Make every question fail (`true`), as a host that is stopped does, or answer again.
    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// The `owner/name` of each question, in order.
    pub fn asked(&self) -> Vec<String> {
        self.asked.get()
    }
}

#[async_trait]
impl RepoAccess for StaticRepos {
    async fn may(
        &self,
        token: &SecretString,
        owner: &str,
        name: &str,
        need: Need,
    ) -> Result<bool, RepoAccessError> {
        self.asked
            .with(|asked| asked.push(format!("{owner}/{name}")));
        if self.down.load(Ordering::SeqCst) {
            return Err(RepoAccessError::Unreachable);
        }
        if token.expose_secret() != self.token {
            return Err(RepoAccessError::TokenRejected);
        }
        Ok(self
            .repos
            .read(|repos| repos.get(&format!("{owner}/{name}")).copied())
            .is_some_and(|(read, write)| match need {
                Need::Read => read,
                Need::Write => write,
            }))
    }
}
