//! The database settings every Postgres-backed process takes: the direct URL and the pool.
//!
//! | Variable | Key | Meaning | Default |
//! |---|---|---|---|
//! | `ADAM_DATABASE_DIRECT_URL` | `database.directUrl` | the database itself, for what a transaction-mode pooler cannot carry: the migration's session advisory lock and the notification listener's `LISTEN`; never equal to `DATABASE_URL` | unset: `DATABASE_URL` |
//! | `ADAM_DATABASE_POOL_MAX_CONNECTIONS` | `database.pool.maxConnections` | the most connections the pool opens, 2 to 65535 | `16` |
//! | `ADAM_DATABASE_POOL_MIN_CONNECTIONS` | `database.pool.minConnections` | connections kept open while idle, 0 to the maximum | `0` |
//! | `ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS` | `database.pool.acquireTimeoutMs` | how long a request waits for a connection, 1 to 2592000000 | `30000` |
//! | `ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS` | `database.pool.idleTimeoutMs` | an idle connection above the minimum is closed after this; `0` never | `0` |
//! | `ADAM_DATABASE_POOL_MAX_LIFETIME_MS` | `database.pool.maxLifetimeMs` | a connection is replaced after this; `0` never | `0` |
//! | `ADAM_DATABASE_STATEMENT_TIMEOUT_MS` | `database.statementTimeoutMs` | `SET LOCAL statement_timeout` in each transaction, 0 to 86400000; `0` none | `0` |
//!
//! | `ADAM_STORE_WRITE_PATH` | `database.writePath` | how the commit and the journal append are applied, Postgres only: `direct` (the function is called from the caller's task) or `queue` (a pgmq message that a consumer applies by calling the same function; needs a build with the `pgmq` feature and pgmq in the database, and **refuses to start** without either, [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md) decision 3) | `direct` |
//!
//! `ADAM_PG_POOL_SIZE` and `ADAM_PG_STATEMENT_TIMEOUT_MS` are **deprecated aliases** of the first
//! and last: read only when the new name is unset, with a warning at startup; both set to different
//! values is a startup error. Only Postgres reads these; other stores ignore them.
//!
//! This process has no configuration file of its own, so there is no YAML form: the keys are the
//! names the Helm chart (`database.*` values) and the other backends use.

use secrecy::{ExposeSecret, SecretString};

const MAX_DURATION_MS: u64 = 30 * 86_400_000;
const MAX_STATEMENT_TIMEOUT_MS: u64 = 86_400_000;
const MIN_POOL: u32 = 2;
const MAX_POOL: u32 = 65_535;

/// The pool's numbers as read. Milliseconds; `0` for the two age limits means never.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolValues {
    /// `ADAM_DATABASE_POOL_MAX_CONNECTIONS`.
    pub max_connections: u32,
    /// `ADAM_DATABASE_POOL_MIN_CONNECTIONS`.
    pub min_connections: u32,
    /// `ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS`.
    pub acquire_timeout_ms: u64,
    /// `ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS`.
    pub idle_timeout_ms: u64,
    /// `ADAM_DATABASE_POOL_MAX_LIFETIME_MS`.
    pub max_lifetime_ms: u64,
    /// `ADAM_DATABASE_STATEMENT_TIMEOUT_MS`.
    pub statement_timeout_ms: u64,
}

impl Default for PoolValues {
    fn default() -> Self {
        Self {
            max_connections: 16,
            min_connections: 0,
            acquire_timeout_ms: 30_000,
            idle_timeout_ms: 0,
            max_lifetime_ms: 0,
            statement_timeout_ms: 0,
        }
    }
}

/// `ADAM_STORE_WRITE_PATH`: how a Postgres store applies the writes the queue path carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WritePath {
    /// The caller's task calls the database function.
    #[default]
    Direct,
    /// A pgmq message, applied by a consumer that calls the same function.
    Queue,
}

/// The database settings beyond `DATABASE_URL`.
#[derive(Clone, Default)]
pub struct DatabaseSettings {
    /// `ADAM_STORE_WRITE_PATH`.
    pub write_path: WritePath,
    /// `ADAM_DATABASE_DIRECT_URL`.
    pub direct_url: Option<SecretString>,
    /// The pool.
    pub pool: PoolValues,
    /// Deprecated variables that were read, for one warning each at startup.
    pub deprecated: Vec<&'static str>,
}

impl std::fmt::Debug for DatabaseSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseSettings")
            .field(
                "direct_url",
                &self.direct_url.as_ref().map(|_| "[REDACTED]"),
            )
            .field("pool", &self.pool)
            .field("write_path", &self.write_path)
            .finish()
    }
}

/// One number: the new variable, else the deprecated alias, in `min..=max`.
#[allow(clippy::too_many_arguments)]
fn number<T: std::str::FromStr + PartialOrd + std::fmt::Display + Copy>(
    get: &impl Fn(&str) -> Option<String>,
    name: &'static str,
    alias: Option<&'static str>,
    range: (T, T),
    default: T,
    deprecated: &mut Vec<&'static str>,
    problems: &mut Vec<String>,
) -> T {
    let read = |var: &'static str, problems: &mut Vec<String>| -> Option<Option<T>> {
        let raw = get(var)?;
        Some(match raw.trim().parse::<T>() {
            Ok(v) if v >= range.0 && v <= range.1 => Some(v),
            _ => {
                problems.push(format!(
                    "{var} must be a whole number from {} to {}",
                    range.0, range.1
                ));
                None
            }
        })
    };
    let new = read(name, problems);
    let old = alias.and_then(|a| read(a, problems).map(|v| (a, v)));
    match (new, old) {
        (Some(v), None) => v.unwrap_or(default),
        (None, None) => default,
        (None, Some((a, v))) => {
            deprecated.push(a);
            v.unwrap_or(default)
        }
        (Some(v), Some((a, w))) => {
            deprecated.push(a);
            if let (Some(v), Some(w)) = (v, w)
                && v != w
            {
                problems.push(format!(
                    "{name} and its deprecated alias {a} are both set to different values"
                ));
            }
            v.unwrap_or(default)
        }
    }
}

impl DatabaseSettings {
    /// Read the variables of the table in the [module docs](self) through `lookup` (`None` =
    /// unset; a blank value counts as unset). Every bad value adds a line to `problems` naming the
    /// variable, never its value; `database_url` is `DATABASE_URL`, which the direct URL must
    /// differ from.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        database_url: &str,
        problems: &mut Vec<String>,
    ) -> Self {
        let get = |name: &str| lookup(name).filter(|v| !v.trim().is_empty());
        let d = PoolValues::default();
        let mut deprecated = Vec::new();
        let max_connections = number(
            &get,
            "ADAM_DATABASE_POOL_MAX_CONNECTIONS",
            Some("ADAM_PG_POOL_SIZE"),
            (MIN_POOL, MAX_POOL),
            d.max_connections,
            &mut deprecated,
            problems,
        );
        let min_connections = number(
            &get,
            "ADAM_DATABASE_POOL_MIN_CONNECTIONS",
            None,
            (0, MAX_POOL),
            d.min_connections,
            &mut deprecated,
            problems,
        );
        if min_connections > max_connections {
            problems.push(
                "ADAM_DATABASE_POOL_MIN_CONNECTIONS must not exceed ADAM_DATABASE_POOL_MAX_CONNECTIONS"
                    .into(),
            );
        }
        let acquire_timeout_ms = number(
            &get,
            "ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS",
            None,
            (1, MAX_DURATION_MS),
            d.acquire_timeout_ms,
            &mut deprecated,
            problems,
        );
        let idle_timeout_ms = number(
            &get,
            "ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS",
            None,
            (0, MAX_DURATION_MS),
            d.idle_timeout_ms,
            &mut deprecated,
            problems,
        );
        let max_lifetime_ms = number(
            &get,
            "ADAM_DATABASE_POOL_MAX_LIFETIME_MS",
            None,
            (0, MAX_DURATION_MS),
            d.max_lifetime_ms,
            &mut deprecated,
            problems,
        );
        let statement_timeout_ms = number(
            &get,
            "ADAM_DATABASE_STATEMENT_TIMEOUT_MS",
            Some("ADAM_PG_STATEMENT_TIMEOUT_MS"),
            (0, MAX_STATEMENT_TIMEOUT_MS),
            d.statement_timeout_ms,
            &mut deprecated,
            problems,
        );
        let write_path = match get("ADAM_STORE_WRITE_PATH").as_deref().map(str::trim) {
            None => WritePath::Direct,
            Some(raw) if raw.eq_ignore_ascii_case("direct") => WritePath::Direct,
            Some(raw) if raw.eq_ignore_ascii_case("queue") => WritePath::Queue,
            Some(_) => {
                problems.push("ADAM_STORE_WRITE_PATH must be direct or queue".into());
                WritePath::Direct
            }
        };
        let direct_url = get("ADAM_DATABASE_DIRECT_URL").map(|raw| {
            if raw.trim() == database_url.trim() {
                problems.push(
                    "ADAM_DATABASE_DIRECT_URL must differ from DATABASE_URL (leave it unset to use \
                     DATABASE_URL)"
                        .into(),
                );
            }
            SecretString::from(raw)
        });
        Self {
            write_path,
            direct_url,
            pool: PoolValues {
                max_connections,
                min_connections,
                acquire_timeout_ms,
                idle_timeout_ms,
                max_lifetime_ms,
                statement_timeout_ms,
            },
            deprecated,
        }
    }

    /// The direct URL's text, if set.
    pub fn direct_url_str(&self) -> Option<&str> {
        self.direct_url.as_ref().map(|u| u.expose_secret())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn parse(vars: &[(&str, &str)]) -> (DatabaseSettings, Vec<String>) {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let mut problems = Vec::new();
        let s = DatabaseSettings::parse(
            &|n| map.get(n).cloned(),
            "postgres://u:p@pool/db",
            &mut problems,
        );
        (s, problems)
    }

    #[test]
    fn nothing_set_is_todays_behaviour() {
        let (s, problems) = parse(&[]);
        assert!(problems.is_empty());
        assert_eq!(s.pool, PoolValues::default());
        assert!(s.direct_url.is_none() && s.deprecated.is_empty());
    }

    #[test]
    fn the_write_path_is_direct_or_queue() {
        assert_eq!(parse(&[]).0.write_path, WritePath::Direct);
        let (s, problems) = parse(&[("ADAM_STORE_WRITE_PATH", " Queue ")]);
        assert!(problems.is_empty());
        assert_eq!(s.write_path, WritePath::Queue);
        let (s, problems) = parse(&[("ADAM_STORE_WRITE_PATH", "pgmq")]);
        assert_eq!(s.write_path, WritePath::Direct);
        assert_eq!(problems, ["ADAM_STORE_WRITE_PATH must be direct or queue"]);
    }

    #[test]
    fn every_variable_is_read() {
        let (s, problems) = parse(&[
            ("ADAM_DATABASE_DIRECT_URL", "postgres://u:p@db/db"),
            ("ADAM_DATABASE_POOL_MAX_CONNECTIONS", "40"),
            ("ADAM_DATABASE_POOL_MIN_CONNECTIONS", "4"),
            ("ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS", "5000"),
            ("ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS", "60000"),
            ("ADAM_DATABASE_POOL_MAX_LIFETIME_MS", "1800000"),
            ("ADAM_DATABASE_STATEMENT_TIMEOUT_MS", "2500"),
        ]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(s.direct_url_str(), Some("postgres://u:p@db/db"));
        assert_eq!(
            s.pool,
            PoolValues {
                max_connections: 40,
                min_connections: 4,
                acquire_timeout_ms: 5000,
                idle_timeout_ms: 60_000,
                max_lifetime_ms: 1_800_000,
                statement_timeout_ms: 2500,
            }
        );
    }

    #[test]
    fn the_deprecated_aliases_work_alone_and_are_reported() {
        let (s, problems) = parse(&[
            ("ADAM_PG_POOL_SIZE", "8"),
            ("ADAM_PG_STATEMENT_TIMEOUT_MS", "900"),
        ]);
        assert!(problems.is_empty());
        assert_eq!(
            (s.pool.max_connections, s.pool.statement_timeout_ms),
            (8, 900)
        );
        assert_eq!(
            s.deprecated,
            ["ADAM_PG_POOL_SIZE", "ADAM_PG_STATEMENT_TIMEOUT_MS"]
        );
    }

    #[test]
    fn an_alias_and_its_new_name_agree_or_it_is_an_error() {
        let (s, problems) = parse(&[
            ("ADAM_PG_POOL_SIZE", "8"),
            ("ADAM_DATABASE_POOL_MAX_CONNECTIONS", "8"),
        ]);
        assert!(problems.is_empty());
        assert_eq!(s.pool.max_connections, 8);
        let (_, problems) = parse(&[
            ("ADAM_PG_POOL_SIZE", "8"),
            ("ADAM_DATABASE_POOL_MAX_CONNECTIONS", "9"),
        ]);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("ADAM_PG_POOL_SIZE"));
    }

    #[test]
    fn bounds_and_refusals_name_the_variable_and_never_the_url() {
        for (var, bad) in [
            ("ADAM_DATABASE_POOL_MAX_CONNECTIONS", "1"),
            ("ADAM_DATABASE_POOL_MAX_CONNECTIONS", "65536"),
            ("ADAM_DATABASE_POOL_MAX_CONNECTIONS", "many"),
            ("ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS", "0"),
            ("ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS", "-1"),
            ("ADAM_DATABASE_POOL_MAX_LIFETIME_MS", "2592000001"),
            ("ADAM_DATABASE_STATEMENT_TIMEOUT_MS", "86400001"),
        ] {
            let (_, problems) = parse(&[(var, bad)]);
            assert_eq!(problems.len(), 1, "{var}={bad}: {problems:?}");
            assert!(problems[0].starts_with(var), "{problems:?}");
        }
        let (_, problems) = parse(&[("ADAM_DATABASE_POOL_MIN_CONNECTIONS", "17")]);
        assert!(problems[0].contains("MIN_CONNECTIONS"), "{problems:?}");
        let (_, problems) = parse(&[("ADAM_DATABASE_DIRECT_URL", "postgres://u:p@pool/db")]);
        assert!(problems[0].contains("must differ"), "{problems:?}");
        assert!(!problems[0].contains("u:p"));
    }
}
