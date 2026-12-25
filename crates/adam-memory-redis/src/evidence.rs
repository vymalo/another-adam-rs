//! The L2 [`Evidence`] port on Redis: [`RedisEvidence`].
//!
//! One Redis hash per configured [`MemoryScope`]:
//!
//! ```text
//! <prefix>:ev:<scope_len>:<scope>        (prefix "adam-memory:v1" by default)
//! ```
//!
//! The field is the promotion id (64 hexadecimal digits) followed by the opaque label of the L1
//! scope, so the pair is unambiguous; the value is the [`EvidenceRecord`] as JSON. The second path
//! segment, `ev`, is never a number, so an evidence key can never be a lesson key of
//! [`RedisMemory`](crate::RedisMemory).
//!
//! A **tombstone** is a field of the same hash, `!<promotion id>`: `forget` is one Lua script call
//! that writes it and deletes the problem's record fields, and `submit` answers (and drops) a
//! submission whose id has one. Keeping it in the one hash keeps each script on one key. The
//! bound counts record fields only.
//!
//! `submit` is **one Lua script call**: it refuses a new field when the hash already holds
//! `records_per_scope` of them, and otherwise sets the field, so a second submission replaces the
//! first and concurrent writers stay within the bound. `gather` is one `HGETALL`, filtered on
//! `last_observed` in Rust so the comparison is exact. The rules are [`prepare_evidence`]'s. The
//! durability notes of the crate apply (AOF and `maxmemory-policy noeviction`).

use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    Audience, DynEvidence, Evidence, EvidenceDraft, EvidenceRecord, EvidenceScopes,
    EvidenceSettings, MemoryError, MemoryResult, MemoryScope, PromotionId, prepare_evidence,
    sort_evidence_freshest_first,
};
use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{Client, RedisError, Script};
use tokio::sync::Mutex;

use crate::{DEFAULT_KEY_PREFIX, storage};

/// `submit`: KEYS[1] the scope's hash; ARGV: the field, the record's JSON, the limit, the promotion
/// id. Answers `ok`, `full` or `forgotten` (a tombstone field, `!<id>`, is in the hash). The bound
/// counts the record fields only: a tombstone takes no place.
const SUBMIT: &str = r#"
if redis.call('HEXISTS', KEYS[1], '!' .. ARGV[4]) == 1 then return 'forgotten' end
local held = 0
for _, field in ipairs(redis.call('HKEYS', KEYS[1])) do
  if string.sub(field, 1, 1) ~= '!' then held = held + 1 end
end
if redis.call('HEXISTS', KEYS[1], ARGV[1]) == 0 and held >= tonumber(ARGV[3]) then
  return 'full'
end
redis.call('HSET', KEYS[1], ARGV[1], ARGV[2])
return 'ok'
"#;

/// `forget`: KEYS[1] the scope's hash; ARGV: the promotion id. Writes the tombstone field `!<id>`
/// and deletes every record field that starts with the id; answers how many it deleted.
const FORGET: &str = r#"
redis.call('HSET', KEYS[1], '!' .. ARGV[1], '1')
local gone = 0
for _, field in ipairs(redis.call('HKEYS', KEYS[1])) do
  if string.sub(field, 1, 1) ~= '!' and string.sub(field, 1, #ARGV[1]) == ARGV[1] then
    redis.call('HDEL', KEYS[1], field)
    gone = gone + 1
  end
end
return gone
"#;

/// The L2 [`Evidence`] port on Redis: one configured scope, one hash.
///
/// Built with [`RedisEvidence::open`], which only parses the URL; nothing connects until the first
/// call, and an unreachable Redis is a `Transient` error.
pub struct RedisEvidence {
    settings: EvidenceSettings,
    scope: MemoryScope,
    client: Client,
    key_prefix: String,
    connection: Arc<Mutex<Option<MultiplexedConnection>>>,
    submit: Script,
    forget: Script,
}

impl RedisEvidence {
    /// Parse `url` and build an adapter for `scope`.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Backend`] when the URL does not parse as a Redis address.
    pub fn open(
        url: impl AsRef<str>,
        settings: EvidenceSettings,
        scope: MemoryScope,
    ) -> MemoryResult<Self> {
        let client = Client::open(url.as_ref()).map_err(MemoryError::backend)?;
        Ok(Self {
            settings,
            scope,
            client,
            key_prefix: DEFAULT_KEY_PREFIX.to_owned(),
            connection: Arc::default(),
            submit: Script::new(SUBMIT),
            forget: Script::new(FORGET),
        })
    }

    /// Override the key prefix (default `adam-memory:v1`).
    #[must_use]
    pub fn with_key_prefix(self, prefix: impl Into<String>) -> Self {
        Self {
            key_prefix: prefix.into(),
            ..self
        }
    }

    /// The scope it is configured with.
    #[must_use]
    pub fn scope(&self) -> &MemoryScope {
        &self.scope
    }

    fn key(&self) -> String {
        let scope = self.scope.as_str();
        format!("{}:ev:{}:{}", self.key_prefix, scope.len(), scope)
    }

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

    async fn drop_connection(&self, error: &RedisError) {
        if error.is_connection_dropped() || error.is_io_error() {
            *self.connection.lock().await = None;
        }
    }
}

#[async_trait]
impl Evidence for RedisEvidence {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        let record = prepare_evidence(&self.scope, draft, &self.settings, Timestamp::now())?;
        let key = self.key();
        let limit = self.settings.limits.records_per_scope;
        let field = format!("{}{}", record.promotion_id.as_str(), record.l1_scope);
        let encoded = serde_json::to_string(&record).map_err(MemoryError::backend)?;
        let mut conn = self.connection(&key).await?;
        let mut call = self.submit.key(&key);
        call.arg(&field)
            .arg(&encoded)
            .arg(limit.to_string())
            .arg(record.promotion_id.as_str());
        let answer: String = match call.invoke_async(&mut conn).await {
            Ok(answer) => answer,
            Err(error) => {
                self.drop_connection(&error).await;
                return Err(storage(error, &key));
            }
        };
        match answer.as_str() {
            // A forgotten problem is accepted and dropped (the port's rule).
            "ok" | "forgotten" => Ok(record),
            "full" => Err(MemoryError::EvidenceFull { limit }),
            other => Err(MemoryError::backend(std::io::Error::other(format!(
                "an unexpected script answer: {other:?}"
            )))),
        }
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        self.scope.validate()?;
        let key = self.key();
        let mut conn = self.connection(&key).await?;
        let values: std::collections::HashMap<String, String> =
            match redis::cmd("HGETALL").arg(&key).query_async(&mut conn).await {
                Ok(values) => values,
                Err(error) => {
                    self.drop_connection(&error).await;
                    return Err(storage(error, &key));
                }
            };
        let mut records = Vec::with_capacity(values.len());
        // A field that starts with `!` is a tombstone, not a record.
        for value in values
            .iter()
            .filter(|(field, _)| !field.starts_with('!'))
            .map(|(_, value)| value)
        {
            let record: EvidenceRecord =
                serde_json::from_str(value).map_err(|reason| MemoryError::Corrupt {
                    path: key.clone(),
                    reason: reason.to_string(),
                })?;
            if record.last_observed >= since {
                records.push(record);
            }
        }
        sort_evidence_freshest_first(&mut records);
        Ok(records)
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        self.scope.validate()?;
        audience.validate()?;
        let key = self.key();
        let id = PromotionId::of(root_cause, audience);
        let mut conn = self.connection(&key).await?;
        let mut call = self.forget.key(&key);
        call.arg(id.as_str());
        let gone: i64 = match call.invoke_async(&mut conn).await {
            Ok(gone) => gone,
            Err(error) => {
                self.drop_connection(&error).await;
                return Err(storage(error, &key));
            }
        };
        Ok(gone > 0)
    }
}

impl EvidenceScopes for RedisEvidence {
    /// The same store, connection and settings, for `scope`.
    fn open(&self, scope: &MemoryScope) -> DynEvidence {
        Arc::new(Self {
            scope: scope.clone(),
            settings: self.settings.clone(),
            client: self.client.clone(),
            key_prefix: self.key_prefix.clone(),
            connection: self.connection.clone(),
            submit: self.submit.clone(),
            forget: self.forget.clone(),
        })
    }
}
