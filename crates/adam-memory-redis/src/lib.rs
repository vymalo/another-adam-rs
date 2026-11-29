//! The L2 [`Memory`] port on Redis: [`RedisMemory`].
//!
//! Redis is **L2, a store and not an L1 cache** ([ADR 0081] decision 2): a database reached over
//! the network is L2 even when one agent alone uses it, so this adapter implements [`Memory`] and
//! never `SiMemory`. The lessons that held across L1 scopes are shared across sessions, keyed
//! within the adapter's configured [`MemoryScope`] by audience (decision 4).
//!
//! [ADR 0081]: https://github.com/vymalo/another-adam-rs/blob/main/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md
//!
//! # Keys
//!
//! One Redis hash per `(scope, audience)`:
//!
//! ```text
//! <prefix>:<scope_len>:<scope>:<audience>     (prefix "adam-memory:v1" by default)
//! ```
//!
//! The field is the lesson's stored (scrubbed) root cause, the value the lesson as JSON. The
//! length prefix makes the scope unambiguous whatever bytes it or the audience hold, so two
//! adapters with two scopes over one Redis never share a hash, and the audience is the rest of
//! the key. The rules that decide what a lesson may hold — the scope validation, the scrub, the
//! marker, the address check, the bounds — are [`adam_memory`]'s own, through
//! [`adam_memory::prepare`], so this adapter and the in-process reference enforce
//! the same rules.
//!
//! # Concurrency and connections
//!
//! [`Memory`] is an async port (ADR 0093 decision 1), and this adapter uses the client's async API
//! (`redis` with `tokio-rustls-comp`) directly: it owns no runtime and blocks no thread.
//!
//! A write reads the audience's lessons, checks the bound that counts what is served, and writes
//! one field, under WATCH/MULTI/EXEC: the key is watched, the write runs as one atomic pipeline, and
//! an EXEC that answers nil (the key changed under the write) retries the loop, which gives up after
//! 128 attempts. Retirement is the same transaction, so a retried step lands once and nothing is
//! deleted (decision 10: a retired lesson is kept and no longer served).
//!
//! A WATCH belongs to one connection, so the adapter opens **one connection per call** (a
//! multiplexed async connection used by that call alone) rather than sharing one between callers.
//! That is a round trip's worth of cost per call and no more; a pool is a follow-up, and does not
//! change what the suite proves.
//!
//! # Durability
//!
//! Redis is a cache until its deployment says otherwise. The adapter documents the two settings a
//! lesson store needs — AOF (`appendonly yes`, with `appendfsync everysec` or `always`) and
//! `maxmemory-policy noeviction` — and cannot enforce them: a deployment that chooses an
//! eviction policy silently drops lessons instead of refusing a write. `rediss://` works through
//! the bundled webpki roots.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::collections::HashMap;

use adam_core::Timestamp;
use adam_memory::{
    Audience, Lesson, LessonDraft, LessonSettings, LessonState, Memory, MemoryError, MemoryResult,
    MemoryScope, prepare, sort_lessons_newest_first,
};
use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{Client, RedisError};

/// The key prefix a [`RedisMemory`] is built with when none is given.
const DEFAULT_KEY_PREFIX: &str = "adam-memory:v1";

/// How often a write retries the WATCH/MULTI/EXEC loop before it gives up as a backend failure.
///
/// The sixteen-writer conformance case contends on one audience's key, and each writer expects on
/// the order of sixteen retries (one per competing writer), so 128 keeps a wide margin and removes
/// a flake class; the loop is still bounded and gives up as a `Transient` failure.
const WRITE_ATTEMPTS: u32 = 128;

/// The L2 [`Memory`] port on Redis: one configured scope, one hash per audience.
///
/// Built with [`RedisMemory::open`], which parses the URL and refuses one this client cannot
/// read, so a deployment fails at startup rather than at its first lesson (ADR 0081 decision 12).
/// Nothing connects until the first call; at run time an unreachable Redis is a `Transient`
/// error and the run goes on without its memory.
pub struct RedisMemory {
    settings: LessonSettings,
    scope: MemoryScope,
    client: Client,
    key_prefix: String,
}

impl RedisMemory {
    /// Parse `url` and build an adapter for `scope`.
    ///
    /// Nothing connects until the first call; a URL this client cannot parse is refused here, so
    /// a deployment fails at startup rather than at the first lesson (ADR 0081 decision 12).
    ///
    /// # Errors
    ///
    /// [`MemoryError::Backend`] when the URL does not parse as a Redis address.
    pub fn open(
        url: impl AsRef<str>,
        settings: LessonSettings,
        scope: MemoryScope,
    ) -> MemoryResult<Self> {
        let client = Client::open(url.as_ref()).map_err(MemoryError::backend)?;
        Ok(Self {
            settings,
            scope,
            client,
            key_prefix: DEFAULT_KEY_PREFIX.to_owned(),
        })
    }

    /// Override the key prefix (default `adam-memory:v1`).
    ///
    /// A deployment that shares one Redis with other applications gives its own; every key of the
    /// adapter carries it.
    #[must_use]
    pub fn with_key_prefix(self, prefix: impl Into<String>) -> Self {
        Self {
            key_prefix: prefix.into(),
            ..self
        }
    }

    /// The settings it was built with.
    #[must_use]
    pub fn settings(&self) -> &LessonSettings {
        &self.settings
    }

    /// The scope it is configured with.
    #[must_use]
    pub fn scope(&self) -> &MemoryScope {
        &self.scope
    }

    /// The hash that holds one audience's lessons: `<prefix>:<scope_len>:<scope>:<audience>`.
    fn key(&self, audience: &Audience) -> String {
        let scope = self.scope.as_str();
        format!("{}:{}:{}:{}", self.key_prefix, scope.len(), scope, audience)
    }

    /// A connection for one call: a WATCH belongs to its connection, so every call opens its own
    /// instead of sharing one.
    async fn connection(&self, key: &str) -> MemoryResult<MultiplexedConnection> {
        self.client
            .get_multiplexed_async_connection()
            .await
            .map_err(|error| storage(error, key))
    }

    /// Every lesson the audience's hash holds.
    async fn lessons(conn: &mut MultiplexedConnection, key: &str) -> MemoryResult<Vec<Lesson>> {
        let all: HashMap<String, String> = redis::cmd("HGETALL")
            .arg(key)
            .query_async(conn)
            .await
            .map_err(|error| storage(error, key))?;
        all.into_values()
            .map(|value| {
                serde_json::from_str(&value).map_err(|reason| MemoryError::Corrupt {
                    path: key.to_owned(),
                    reason: reason.to_string(),
                })
            })
            .collect()
    }

    /// Write `lesson` under its root cause if `key` is unchanged since the WATCH: `false` when the
    /// EXEC answered nil and the caller must retry.
    async fn put(
        conn: &mut MultiplexedConnection,
        key: &str,
        lesson: &Lesson,
    ) -> MemoryResult<bool> {
        let encoded = serde_json::to_string(lesson).map_err(MemoryError::backend)?;
        let landed: Option<(usize,)> = redis::pipe()
            .atomic()
            .hset(key, &lesson.root_cause, encoded)
            .query_async(conn)
            .await
            .map_err(|error| storage(error, key))?;
        Ok(landed.is_some())
    }

    async fn watch(conn: &mut MultiplexedConnection, key: &str) -> MemoryResult<()> {
        redis::cmd("WATCH")
            .arg(key)
            .query_async::<()>(conn)
            .await
            .map_err(|error| storage(error, key))
    }
}

#[async_trait]
impl Memory for RedisMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        let prepared = prepare(&self.scope, draft, &self.settings, Timestamp::now())?;
        let key = self.key(&prepared.audience);
        let mut conn = self.connection(&key).await?;
        for _ in 0..WRITE_ATTEMPTS {
            Self::watch(&mut conn, &key).await?;
            let lessons = Self::lessons(&mut conn, &key).await?;
            let served = lessons
                .iter()
                .filter(|lesson| lesson.state.is_served())
                .count();
            let already_served = lessons
                .iter()
                .any(|lesson| lesson.root_cause == prepared.root_cause && lesson.state.is_served());
            if !already_served && served >= self.settings.limits.lessons_per_audience {
                return Err(MemoryError::AudienceFull {
                    limit: self.settings.limits.lessons_per_audience,
                });
            }
            let mut lesson = prepared.clone();
            if let Some(existing) = lessons
                .iter()
                .find(|existing| existing.root_cause == lesson.root_cause)
            {
                // An upsert keeps the creation time, and a fresh approval serves a retired
                // lesson again when a slot is free.
                lesson.created = existing.created;
            }
            if Self::put(&mut conn, &key, &lesson).await? {
                return Ok(lesson);
            }
            // The key changed between WATCH and EXEC: retry.
        }
        Err(MemoryError::backend(std::io::Error::other(
            "the audience's lessons changed under every write attempt",
        )))
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.scope.validate()?;
        audience.validate()?;
        let key = self.key(audience);
        let mut conn = self.connection(&key).await?;
        let mut lessons = Self::lessons(&mut conn, &key).await?;
        lessons.retain(|lesson| lesson.state.is_served());
        sort_lessons_newest_first(&mut lessons);
        Ok(lessons)
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.scope.validate()?;
        audience.validate()?;
        let key = self.key(audience);
        let mut conn = self.connection(&key).await?;
        for _ in 0..WRITE_ATTEMPTS {
            Self::watch(&mut conn, &key).await?;
            let stored: Option<String> = redis::cmd("HGET")
                .arg(&key)
                .arg(root_cause)
                .query_async(&mut conn)
                .await
                .map_err(|error| storage(error, &key))?;
            let Some(stored) = stored else {
                return Err(MemoryError::LessonNotFound(root_cause.to_owned()));
            };
            let mut lesson: Lesson =
                serde_json::from_str(&stored).map_err(|reason| MemoryError::Corrupt {
                    path: key.clone(),
                    reason: reason.to_string(),
                })?;
            if lesson.state == LessonState::Retired {
                // A retried step lands once: the retirement is already there.
                return Ok(lesson);
            }
            let now = Timestamp::now();
            lesson.state = LessonState::Retired;
            lesson.retired_at = Some(now);
            lesson.updated = now;
            if Self::put(&mut conn, &key, &lesson).await? {
                return Ok(lesson);
            }
            // The key changed between WATCH and EXEC: retry.
        }
        Err(MemoryError::backend(std::io::Error::other(
            "the audience's lessons changed under every retire attempt",
        )))
    }
}

/// What a Redis failure becomes: a backend error, except a `WRONGTYPE` reply on our own key,
/// which is a value this adapter does not own the shape of, and so is corrupt.
fn storage(error: RedisError, key: &str) -> MemoryError {
    if error.code() == Some("WRONGTYPE") {
        MemoryError::Corrupt {
            path: key.to_owned(),
            reason: "the key holds a value that is not a hash of lessons".to_owned(),
        }
    } else {
        MemoryError::backend(error)
    }
}
