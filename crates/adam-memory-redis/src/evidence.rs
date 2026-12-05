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
//! `submit` is **one Lua script call**: it refuses a new field when the hash already holds
//! `records_per_scope` of them, and otherwise sets the field, so a second submission replaces the
//! first and concurrent writers stay within the bound. `gather` is one `HVALS`, filtered on
//! `last_observed` in Rust so the comparison is exact. The rules are [`prepare_evidence`]'s. The
//! durability notes of the crate apply (AOF and `maxmemory-policy noeviction`).

use adam_core::Timestamp;
use adam_memory::{
    Evidence, EvidenceDraft, EvidenceRecord, EvidenceSettings, MemoryError, MemoryResult,
    MemoryScope, prepare_evidence, sort_evidence_freshest_first,
};
use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{Client, RedisError, Script};
use tokio::sync::Mutex;

use crate::{DEFAULT_KEY_PREFIX, storage};

/// `submit`: KEYS[1] the scope's hash; ARGV: the field, the record's JSON, the limit. Answers `ok`
/// or `full`.
const SUBMIT: &str = r#"
if redis.call('HEXISTS', KEYS[1], ARGV[1]) == 0
   and redis.call('HLEN', KEYS[1]) >= tonumber(ARGV[3]) then
  return 'full'
end
redis.call('HSET', KEYS[1], ARGV[1], ARGV[2])
return 'ok'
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
    connection: Mutex<Option<MultiplexedConnection>>,
    submit: Script,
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
            connection: Mutex::new(None),
            submit: Script::new(SUBMIT),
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
        call.arg(&field).arg(&encoded).arg(limit.to_string());
        let answer: String = match call.invoke_async(&mut conn).await {
            Ok(answer) => answer,
            Err(error) => {
                self.drop_connection(&error).await;
                return Err(storage(error, &key));
            }
        };
        match answer.as_str() {
            "ok" => Ok(record),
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
        let values: Vec<String> = match redis::cmd("HVALS").arg(&key).query_async(&mut conn).await {
            Ok(values) => values,
            Err(error) => {
                self.drop_connection(&error).await;
                return Err(storage(error, &key));
            }
        };
        let mut records = Vec::with_capacity(values.len());
        for value in &values {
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
}
