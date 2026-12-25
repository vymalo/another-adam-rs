//! The L2 [`Memory`] port on Redis: [`RedisMemory`].
//!
//! Redis is **L2, a store and not an L1 cache** (ADR 0081 decision 2): a database reached over
//! the network is L2 even when one agent alone uses it, so this adapter implements [`Memory`] and
//! never `SiMemory`. The lessons that held across L1 scopes are shared across sessions, keyed
//! within the adapter's configured [`MemoryScope`] by audience (decision 4).
//!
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
//! `record` and `retire` are **one Lua script call each** (ADR 0094 D1), so a write is atomic on
//! the server and there is no `WATCH`, no retry loop and no read-modify-write in Rust: the script
//! counts what the audience serves, checks the bound, keeps the creation time and writes one field.
//! The audience's hash is the script's only key, passed in `KEYS` (so the scripts stay valid on a
//! cluster). Each script is hashed once when the adapter is built and called with `EVALSHA`; a
//! server that does not have it answers `NOSCRIPT`, the client loads it (`SCRIPT LOAD`) and calls
//! again, so a restart or a `SCRIPT FLUSH` costs one extra call. `FUNCTION` (Redis 7) is not used,
//! so older servers and Valkey work. `recall` is one `HVALS`.
//!
//! The scripts do not re-encode a lesson (a Lua JSON encoder turns an empty list into an object):
//! Rust sends the lesson's JSON, and the script reads the fields it needs with `cjson` and changes
//! the stored text by exact replacement (`created`, and for a retirement `state`, `retired_at` and
//! `updated`), which the next read parses as the lesson it is.
//!
//! One connection is shared by every call (a multiplexed async connection opened by the first call),
//! and dropped after a connection error so the next call opens another.
//!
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

mod evidence;

pub use evidence::RedisEvidence;

use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    Audience, DynMemory, Lesson, LessonDraft, LessonSettings, Memory, MemoryError, MemoryResult,
    MemoryScope, MemoryScopes, prepare, sort_lessons_newest_first,
};
use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{Client, RedisError, Script};
use tokio::sync::Mutex;

/// The key prefix a [`RedisMemory`] is built with when none is given.
const DEFAULT_KEY_PREFIX: &str = "adam-memory:v1";

/// Replace the first plain occurrence of `from` in `s` by `to`; `nil` when it is not there.
const LUA_SWAP: &str = r#"
local function swap(s, from, to)
  local i, j = string.find(s, from, 1, true)
  if not i then return nil end
  return string.sub(s, 1, i - 1) .. to .. string.sub(s, j + 1)
end
local function lesson_of(text)
  local ok, value = pcall(cjson.decode, text)
  if not ok or type(value) ~= 'table' then return nil end
  return value
end
"#;

/// `record`: KEYS[1] the audience's hash; ARGV: root cause, the lesson's JSON, the limit, the JSON
/// text of the lesson's new `created`. Answers `{'ok', lesson}`, `{'full'}` or `{'corrupt', why}`.
const RECORD: &str = r#"
local served = 0
for _, text in ipairs(redis.call('HVALS', KEYS[1])) do
  local value = lesson_of(text)
  if not value then return {'corrupt', 'a stored value is not a lesson'} end
  if value.state == 'active' then served = served + 1 end
end
local lesson = ARGV[2]
local already = false
local current = redis.call('HGET', KEYS[1], ARGV[1])
if current then
  local held = lesson_of(current)
  if not held or type(held.created) ~= 'string' then
    return {'corrupt', 'a stored value is not a lesson'}
  end
  already = held.state == 'active'
  lesson = swap(lesson, '"created":' .. ARGV[4], '"created":"' .. held.created .. '"')
  if not lesson then return {'corrupt', 'the lesson to write has no creation time'} end
end
if not already and served >= tonumber(ARGV[3]) then return {'full'} end
redis.call('HSET', KEYS[1], ARGV[1], lesson)
return {'ok', lesson}
"#;

/// `retire`: KEYS[1] the audience's hash; ARGV: root cause, the JSON text of the time. Answers
/// `{'ok', lesson}`, `{'notfound'}` or `{'corrupt', why}`. A retired lesson is answered as stored.
const RETIRE: &str = r#"
local stored = redis.call('HGET', KEYS[1], ARGV[1])
if not stored then return {'notfound'} end
local held = lesson_of(stored)
if not held or type(held.state) ~= 'string' or type(held.updated) ~= 'string' then
  return {'corrupt', 'a stored value is not a lesson'}
end
if held.state == 'retired' then return {'ok', stored} end
local lesson = swap(stored, '"state":"' .. held.state .. '"', '"state":"retired"')
if lesson then lesson = swap(lesson, '"retired_at":null', '"retired_at":' .. ARGV[2]) end
if lesson then lesson = swap(lesson, '"updated":"' .. held.updated .. '"', '"updated":' .. ARGV[2]) end
if not lesson then return {'corrupt', 'a stored lesson has an unexpected shape'} end
redis.call('HSET', KEYS[1], ARGV[1], lesson)
return {'ok', lesson}
"#;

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
    /// The one connection every call shares, opened by the first.
    connection: Arc<Mutex<Option<MultiplexedConnection>>>,
    record: Script,
    retire: Script,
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
            connection: Arc::default(),
            record: Script::new(&format!("{LUA_SWAP}{RECORD}")),
            retire: Script::new(&format!("{LUA_SWAP}{RETIRE}")),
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

    /// The shared connection, opened by the first call that needs it. A multiplexed connection is
    /// a cheap handle: every call uses its own clone of one socket.
    async fn connection(&self, key: &str) -> MemoryResult<MultiplexedConnection> {
        let mut slot = self.connection.lock().await;
        if let Some(open) = slot.as_ref() {
            return Ok(open.clone());
        }
        let opened = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(|error| storage(error, key))?;
        *slot = Some(opened.clone());
        Ok(opened)
    }

    /// Drop the shared connection after an error that says it is gone, so the next call opens one.
    async fn drop_connection(&self, error: &RedisError) {
        if error.is_connection_dropped() || error.is_io_error() {
            *self.connection.lock().await = None;
        }
    }

    /// Run `script` on `key` with `args`: one `EVALSHA`, loaded on `NOSCRIPT`.
    async fn run(&self, script: &Script, key: &str, args: &[&str]) -> MemoryResult<Vec<String>> {
        let mut conn = self.connection(key).await?;
        let mut call = script.key(key);
        for arg in args {
            call.arg(*arg);
        }
        match call.invoke_async(&mut conn).await {
            Ok(reply) => Ok(reply),
            Err(error) => {
                self.drop_connection(&error).await;
                Err(storage(error, key))
            }
        }
    }
}

/// A script's answer, as the adapter reads it.
fn lesson_reply(reply: &[String], key: &str) -> MemoryResult<Lesson> {
    match reply {
        [tag, lesson] if tag == "ok" => {
            serde_json::from_str(lesson).map_err(|reason| MemoryError::Corrupt {
                path: key.to_owned(),
                reason: reason.to_string(),
            })
        }
        [tag, reason] if tag == "corrupt" => Err(MemoryError::Corrupt {
            path: key.to_owned(),
            reason: reason.clone(),
        }),
        other => Err(MemoryError::backend(std::io::Error::other(format!(
            "an unexpected script answer: {other:?}"
        )))),
    }
}

#[async_trait]
impl Memory for RedisMemory {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        let prepared = prepare(&self.scope, draft, &self.settings, Timestamp::now())?;
        let key = self.key(&prepared.audience);
        let limit = self.settings.limits.lessons_per_audience;
        let encoded = serde_json::to_string(&prepared).map_err(MemoryError::backend)?;
        let created = serde_json::to_string(&prepared.created).map_err(MemoryError::backend)?;
        let reply = self
            .run(
                &self.record,
                &key,
                &[&prepared.root_cause, &encoded, &limit.to_string(), &created],
            )
            .await?;
        if reply.first().map(String::as_str) == Some("full") {
            return Err(MemoryError::AudienceFull { limit });
        }
        lesson_reply(&reply, &key)
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        self.scope.validate()?;
        audience.validate()?;
        let key = self.key(audience);
        let mut conn = self.connection(&key).await?;
        let values: Vec<String> = match redis::cmd("HVALS").arg(&key).query_async(&mut conn).await {
            Ok(values) => values,
            Err(error) => {
                self.drop_connection(&error).await;
                return Err(storage(error, &key));
            }
        };
        let mut lessons = values
            .iter()
            .map(|value| {
                serde_json::from_str::<Lesson>(value).map_err(|reason| MemoryError::Corrupt {
                    path: key.clone(),
                    reason: reason.to_string(),
                })
            })
            .collect::<MemoryResult<Vec<_>>>()?;
        lessons.retain(|lesson| lesson.state.is_served());
        sort_lessons_newest_first(&mut lessons);
        Ok(lessons)
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        self.scope.validate()?;
        audience.validate()?;
        let key = self.key(audience);
        let at = serde_json::to_string(&Timestamp::now()).map_err(MemoryError::backend)?;
        let reply = self.run(&self.retire, &key, &[root_cause, &at]).await?;
        if reply.first().map(String::as_str) == Some("notfound") {
            return Err(MemoryError::LessonNotFound(root_cause.to_owned()));
        }
        lesson_reply(&reply, &key)
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.scope.validate()?;
        audience.validate()?;
        let key = self.key(audience);
        let mut conn = self.connection(&key).await?;
        // `HDEL` is atomic: the field goes whatever the lesson's state, and the count says whether
        // there was one. An emptied hash is removed by Redis itself.
        let deleted: i64 = match redis::cmd("HDEL")
            .arg(&key)
            .arg(root_cause)
            .query_async(&mut conn)
            .await
        {
            Ok(deleted) => deleted,
            Err(error) => {
                self.drop_connection(&error).await;
                return Err(storage(error, &key));
            }
        };
        Ok(deleted > 0)
    }
}

impl MemoryScopes for RedisMemory {
    /// The same store, connection and settings, for `scope`.
    fn open(&self, scope: &MemoryScope) -> DynMemory {
        Arc::new(Self {
            scope: scope.clone(),
            settings: self.settings.clone(),
            client: self.client.clone(),
            key_prefix: self.key_prefix.clone(),
            connection: self.connection.clone(),
            record: self.record.clone(),
            retire: self.retire.clone(),
        })
    }
}

/// What a Redis failure becomes: a backend error, except a `WRONGTYPE` reply on our own key,
/// which is a value this adapter does not own the shape of, and so is corrupt.
pub(crate) fn storage(error: RedisError, key: &str) -> MemoryError {
    if error.code() == Some("WRONGTYPE") {
        MemoryError::Corrupt {
            path: key.to_owned(),
            reason: "the key holds a value that is not a hash of lessons".to_owned(),
        }
    } else {
        MemoryError::backend(error)
    }
}
