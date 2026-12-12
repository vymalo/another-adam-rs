//! The keys an assertion is checked with: where they come from, and how long they are kept.
//!
//! A [`KeySource`] fetches the whole set. A [`KeyCache`] keeps the last one for [`KEY_TTL`] and
//! asks the source again at most once in [`MIN_REFRESH`], so that a message that names a `kid`
//! nobody published cannot make the agent hammer the orchestrator. A set that cannot be had is an
//! error and never a guess: the caller refuses the message.

use std::sync::Arc;
use std::time::Duration;

use adam_core::turn::{KeyId, KeySet};
use adam_error::{Classify, ErrorClass};
use async_trait::async_trait;
use jiff::Timestamp;
use tokio::sync::Mutex;

/// How long a fetched set is used before the next message fetches it again: the `max-age` the
/// orchestrator publishes it with (`identity/v1`, "The keys").
pub const KEY_TTL: Duration = Duration::from_secs(300);

/// The shortest time between two fetches, whatever the messages ask: the bound on the refresh.
pub const MIN_REFRESH: Duration = Duration::from_secs(10);

/// Why a key set could not be had. The text holds no URL and no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeySourceError {
    /// The source cannot be reached, answered with an error status, or was too slow.
    #[error("the person keys cannot be fetched")]
    Unreachable,
    /// The source answered, and what it sent is not a key set of the contract.
    #[error("the person keys are not a key set")]
    NotAKeySet,
}

impl Classify for KeySourceError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unreachable => ErrorClass::Transient,
            Self::NotAKeySet => ErrorClass::Corrupt,
        }
    }
}

/// Where the published keys come from: the orchestrator's `GET /identity/v1/jwks.json` in a
/// deployment, a set held in memory in a test (`testkit::StaticKeys`).
#[async_trait]
pub trait KeySource: Send + Sync {
    /// The set as it is now.
    ///
    /// # Errors
    ///
    /// [`KeySourceError`]; the cache fails closed on either.
    async fn fetch(&self) -> Result<KeySet, KeySourceError>;
}

/// What time it is. A test moves it.
pub trait Clock: Send + Sync {
    /// Now.
    fn now(&self) -> Timestamp;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Why the cache has no set to check with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeysUnavailable {
    /// The last fetch failed, or none is old enough to be tried again.
    #[error("the person keys are not available")]
    NotAvailable,
}

struct Held {
    set: Arc<KeySet>,
    fetched_at: Timestamp,
}

#[derive(Default)]
struct State {
    held: Option<Held>,
    /// When the source was last asked, whatever it answered.
    last_try: Option<Timestamp>,
}

/// The last key set, and the rule for asking for the next.
pub struct KeyCache {
    source: Arc<dyn KeySource>,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

impl std::fmt::Debug for KeyCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyCache").finish_non_exhaustive()
    }
}

impl KeyCache {
    /// A cache over `source`, timed by `clock`.
    pub fn new(source: Arc<dyn KeySource>, clock: Arc<dyn Clock>) -> Self {
        Self {
            source,
            clock,
            state: Mutex::new(State::default()),
        }
    }

    /// The set to check a token whose header names `kid` with.
    ///
    /// The held set is used while it is younger than [`KEY_TTL`] and holds `kid`. Otherwise the
    /// source is asked, unless it was asked less than [`MIN_REFRESH`] ago: then the held set is
    /// given as it is (a `kid` it lacks is an unknown key to the caller), or, when the set is
    /// older than [`KEY_TTL`] or there is none, the cache is unavailable. A set past [`KEY_TTL`]
    /// is never used, so keys the orchestrator dropped stop being trusted within minutes even
    /// when it cannot be reached. One fetch runs at a time.
    ///
    /// # Errors
    ///
    /// [`KeysUnavailable`] when no current set could be had.
    pub async fn keys_for(&self, kid: Option<&KeyId>) -> Result<Arc<KeySet>, KeysUnavailable> {
        let now = self.clock.now();
        let mut state = self.state.lock().await;
        let fresh = |held: &Held| age(held.fetched_at, now) < KEY_TTL;
        if let Some(held) = state.held.as_ref().filter(|held| fresh(held))
            && kid.is_none_or(|kid| held.set.key(kid).is_some() || held.set.is_revoked(kid))
        {
            return Ok(Arc::clone(&held.set));
        }
        let may_try = state
            .last_try
            .is_none_or(|last| age(last, now) >= MIN_REFRESH);
        if !may_try {
            return state
                .held
                .as_ref()
                .filter(|held| fresh(held))
                .map(|held| Arc::clone(&held.set))
                .ok_or(KeysUnavailable::NotAvailable);
        }
        state.last_try = Some(now);
        match self.source.fetch().await {
            Ok(set) => {
                let set = Arc::new(set);
                state.held = Some(Held {
                    set: Arc::clone(&set),
                    fetched_at: now,
                });
                Ok(set)
            }
            Err(error) => {
                tracing::warn!(error = %error, "the person keys could not be refreshed");
                // The set held, if still young, is the one the orchestrator published a moment ago.
                state
                    .held
                    .as_ref()
                    .filter(|held| fresh(held))
                    .map(|held| Arc::clone(&held.set))
                    .ok_or(KeysUnavailable::NotAvailable)
            }
        }
    }
}

fn age(since: Timestamp, now: Timestamp) -> Duration {
    now.duration_since(since)
        .try_into()
        .unwrap_or(Duration::ZERO)
}
