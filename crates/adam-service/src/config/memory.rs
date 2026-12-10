//! `MEMORY_URL`: the L2 memory store.

/// The variable that names the deployment's L2 memory store.
pub const MEMORY_URL_ENV: &str = "MEMORY_URL";

/// The L2 memory store `MEMORY_URL` names: the scheme selects the adapter. The URL itself is
/// carried as text and never written to a log (it may carry a password) — the adapter a binary
/// builds over it is the one that opens a connection.
#[derive(Clone, PartialEq, Eq)]
pub enum MemoryStore {
    /// A MongoDB deployment, by its connection string.
    Mongo(String),
    /// A PostgreSQL database, by its connection string.
    Postgres(String),
    /// A Redis server (`redis://`, or `rediss://` over TLS), by its URL.
    Redis(String),
}

impl std::fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The URL may carry a password: never in a log.
        match self {
            Self::Mongo(_) => f.write_str("MemoryStore::Mongo(<url>)"),
            Self::Postgres(_) => f.write_str("MemoryStore::Postgres(<url>)"),
            Self::Redis(_) => f.write_str("MemoryStore::Redis(<url>)"),
        }
    }
}

/// Read [`MEMORY_URL_ENV`]: the L2 store, by the scheme its adapter takes. `adam-coder` and
/// `adam-agent` share this parse (ADR 0081 decisions 4 and 11), each building the adapter over the
/// variant it gets. Unset is no L2 and L1 alone works; a scheme no adapter in this build implements
/// is a problem, named, because a deployment that asks for a store the process cannot reach would
/// silently run without L2 (decision 12: fail closed).
///
/// The caller hands in a lookup that already counts a blank value as unset. Nothing here fails: a
/// bad value is a line in `problems` (the binaries turn a non-empty list into a [`ConfigError`](crate::config::ConfigError),
/// exit 78).
pub fn parse_memory_url(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<MemoryStore> {
    let url = get(MEMORY_URL_ENV)?;
    let url = url.trim();
    if url.starts_with("mongodb://") || url.starts_with("mongodb+srv://") {
        return Some(MemoryStore::Mongo(url.to_owned()));
    }
    if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        return Some(MemoryStore::Postgres(url.to_owned()));
    }
    if url.starts_with("redis://") || url.starts_with("rediss://") {
        return Some(MemoryStore::Redis(url.to_owned()));
    }
    problems.push(format!(
        "{MEMORY_URL_ENV} must name a store this build has an adapter for: `mongodb://`, \
         `mongodb+srv://`, `postgres://`, `postgresql://`, `redis://` or `rediss://` (a URL is never logged; unset it for \
         L1 alone)"
    ));
    None
}
