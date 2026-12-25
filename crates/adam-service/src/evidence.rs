//! [`promotion_evidence`]: the L2 evidence store a deployment's `MEMORY_URL` names, built the same
//! way for both binaries (ADR 0093 decision 3, ADR 0096).
//!
//! The promotion pass files each process's evidence in the store the lessons live in, so a
//! candidate can be agreed by the evidence of **several processes**. With no store, or one that
//! cannot be reached at start, the caller gets `None` and the pass falls back to evidence held by
//! the process alone, which one process can never agree with another (the default policy needs two
//! L1 scopes). A store that cannot be reached is one warning, never a refusal to serve (ADR 0081
//! decision 12).

use adam_memory::{DynEvidenceScopes, EvidenceSettings, MemoryScope};

use crate::MemoryStore;

/// The database `MEMORY_URL` selects for MongoDB: the same one the lessons use.
const MEMORY_DATABASE: &str = "adam_memory";

/// The evidence store for `store`, scrubbed by `settings`: `scope` is the deployment's own, and the
/// pass opens each person's from it where memory is per person.
///
/// PostgreSQL creates its table and function idempotently (`PgEvidence::migrate`), as the lessons'
/// table is. Redis only parses the URL and connects on each call. `None` when no store is named or
/// it cannot be built or reached.
pub async fn promotion_evidence(
    store: Option<&MemoryStore>,
    scope: MemoryScope,
    settings: EvidenceSettings,
) -> Option<DynEvidenceScopes> {
    let store = store?;
    match store {
        #[cfg(feature = "store-postgres")]
        MemoryStore::Postgres(url) => {
            let evidence = match adam_store_postgres::PgEvidence::connect(url, settings, scope)
                .await
            {
                Ok(evidence) => evidence,
                Err(error) => {
                    tracing::warn!(%error, "the L2 evidence store cannot be reached; the promotion pass keeps its evidence in this process");
                    return None;
                }
            };
            if let Err(error) = evidence.migrate().await {
                tracing::warn!(%error, "the L2 evidence table cannot be created; the promotion pass keeps its evidence in this process");
                return None;
            }
            Some(std::sync::Arc::new(evidence))
        }
        #[cfg(feature = "store-mongodb")]
        MemoryStore::Mongo(url) => {
            match adam_store_mongodb::evidence::MongoEvidence::connect(
                url,
                MEMORY_DATABASE,
                settings,
                scope,
            )
            .await
            {
                Ok(evidence) => Some(std::sync::Arc::new(evidence)),
                Err(error) => {
                    tracing::warn!(%error, "the L2 evidence store cannot be reached; the promotion pass keeps its evidence in this process");
                    None
                }
            }
        }
        MemoryStore::Redis(url) => {
            match adam_memory_redis::RedisEvidence::open(url, settings, scope) {
                Ok(evidence) => Some(std::sync::Arc::new(evidence)),
                Err(error) => {
                    tracing::warn!(%error, "the L2 evidence store cannot be reached; the promotion pass keeps its evidence in this process");
                    None
                }
            }
        }
        #[cfg(not(all(feature = "store-postgres", feature = "store-mongodb")))]
        _ => {
            tracing::warn!(
                "this build has no adapter for the L2 evidence store; the promotion pass keeps its evidence in this process"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use adam_memory::Scrubber;

    use super::*;

    fn settings() -> EvidenceSettings {
        EvidenceSettings::new(Scrubber::new(|text: &str| text.to_owned()))
    }

    #[tokio::test]
    async fn no_store_means_no_durable_evidence() {
        assert!(
            promotion_evidence(None, MemoryScope::new("adam-agent"), settings())
                .await
                .is_none()
        );
    }

    /// Redis parses the URL and connects on each call: a good URL builds, a bad one is a warning.
    #[tokio::test]
    async fn a_redis_url_builds_and_a_bad_one_is_none() {
        let good = MemoryStore::Redis("redis://127.0.0.1:1".to_owned());
        assert!(
            promotion_evidence(Some(&good), MemoryScope::new("adam-agent"), settings())
                .await
                .is_some()
        );
        let bad = MemoryStore::Redis("not a url".to_owned());
        assert!(
            promotion_evidence(Some(&bad), MemoryScope::new("adam-agent"), settings())
                .await
                .is_none()
        );
    }

    /// A PostgreSQL or MongoDB store that cannot be reached is `None`, not an error.
    #[cfg(all(feature = "store-postgres", feature = "store-mongodb"))]
    #[tokio::test]
    async fn an_unreachable_database_is_none() {
        let pg = MemoryStore::Postgres("postgres://u:p@127.0.0.1:1/adam".to_owned());
        assert!(
            promotion_evidence(Some(&pg), MemoryScope::new("adam-agent"), settings())
                .await
                .is_none()
        );
        let mongo = MemoryStore::Mongo(
            "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=200&connectTimeoutMS=200".to_owned(),
        );
        // The Mongo client connects lazily: building it succeeds and the first call fails.
        let _ = promotion_evidence(Some(&mongo), MemoryScope::new("adam-agent"), settings()).await;
    }
}
