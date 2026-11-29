//! `PoolSettings`: how big the pool is and how long its connections live.
//!
//! The settings are plain values. Reading them from the environment or a file is the host's job
//! (`adam-service` does it); this module only holds, checks and applies them.

use std::fmt;
use std::time::Duration;

use deadpool_postgres::{Pool, WeakPool};

/// The pool size when nothing says otherwise: 16 connections per process.
pub const DEFAULT_POOL_SIZE: u32 = 16;

/// The smallest `max_connections`. Two, not one: a one-connection pool serializes every store call
/// behind whichever query is running, and the notification publisher shares the pool.
pub const MIN_POOL_SIZE: u32 = 2;

/// The largest `max_connections`.
pub const MAX_POOL_SIZE: u32 = 65_535;

/// The longest statement timeout accepted, one day, in milliseconds.
pub const MAX_STATEMENT_TIMEOUT_MS: u64 = 86_400_000;

/// The longest acquire timeout, idle timeout and lifetime accepted, 30 days, in milliseconds.
pub const MAX_DURATION_MS: u64 = 30 * 86_400_000;

/// The settings of one pool, with the defaults of the behaviour before they were settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolSettings {
    /// The most connections the pool opens (`database.pool.maxConnections`).
    pub max_connections: u32,
    /// Connections kept open while idle (`database.pool.minConnections`); `0` keeps none.
    pub min_connections: u32,
    /// How long a request waits for a connection (`database.pool.acquireTimeoutMs`).
    pub acquire_timeout: Duration,
    /// An idle connection above `min_connections` is closed after this (`idleTimeoutMs`); `None`
    /// never closes one.
    pub idle_timeout: Option<Duration>,
    /// A connection is replaced after this (`maxLifetimeMs`); `None` never replaces one.
    pub max_lifetime: Option<Duration>,
    /// `SET LOCAL statement_timeout` in each transaction the store opens
    /// (`database.statementTimeoutMs`); `0` leaves the server's own setting.
    pub statement_timeout_ms: u64,
}

impl Default for PoolSettings {
    fn default() -> Self {
        Self {
            max_connections: DEFAULT_POOL_SIZE,
            min_connections: 0,
            acquire_timeout: crate::DEFAULT_WAIT_TIMEOUT,
            idle_timeout: None,
            max_lifetime: None,
            statement_timeout_ms: 0,
        }
    }
}

/// A setting that [`PoolSettings::validate`] refused. It names the key, never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolSettingsError {
    /// The YAML key, e.g. `database.pool.maxConnections`.
    pub key: &'static str,
    /// Why it was refused.
    pub reason: String,
}

impl fmt::Display for PoolSettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.key, self.reason)
    }
}

impl std::error::Error for PoolSettingsError {}

impl PoolSettings {
    /// A default pool of `max_connections`, for callers that only size it.
    pub fn with_max(max_connections: u32) -> Self {
        Self {
            max_connections,
            ..Self::default()
        }
    }

    /// Check every bound. The first refusal is returned.
    pub fn validate(&self) -> Result<(), PoolSettingsError> {
        let err = |key, reason: String| Err(PoolSettingsError { key, reason });
        if !(MIN_POOL_SIZE..=MAX_POOL_SIZE).contains(&self.max_connections) {
            return err(
                "database.pool.maxConnections",
                format!(
                    "must be {MIN_POOL_SIZE} to {MAX_POOL_SIZE} (a one-connection pool cannot \
                     serve a query and the notify publisher at once)"
                ),
            );
        }
        if self.min_connections > self.max_connections {
            return err(
                "database.pool.minConnections",
                "must not exceed database.pool.maxConnections".into(),
            );
        }
        if self.acquire_timeout.is_zero()
            || self.acquire_timeout.as_millis() > u128::from(MAX_DURATION_MS)
        {
            return err(
                "database.pool.acquireTimeoutMs",
                format!("must be 1 to {MAX_DURATION_MS}"),
            );
        }
        for (key, value) in [
            ("database.pool.idleTimeoutMs", self.idle_timeout),
            ("database.pool.maxLifetimeMs", self.max_lifetime),
        ] {
            if value.is_some_and(|d| d.as_millis() > u128::from(MAX_DURATION_MS)) {
                return err(key, format!("must be 0 (never) to {MAX_DURATION_MS}"));
            }
        }
        if self.statement_timeout_ms > MAX_STATEMENT_TIMEOUT_MS {
            return err(
                "database.statementTimeoutMs",
                format!("must be 0 (none) to {MAX_STATEMENT_TIMEOUT_MS}"),
            );
        }
        Ok(())
    }

    /// Whether a pool with these settings needs [`spawn_maintenance`]: it holds a minimum open or
    /// retires connections by age.
    pub fn needs_maintenance(&self) -> bool {
        self.min_connections > 0 || self.idle_timeout.is_some() || self.max_lifetime.is_some()
    }

    /// How often maintenance looks at the pool: half the shortest age limit, 1 s to 30 s.
    fn maintenance_interval(&self) -> Duration {
        let shortest = [self.idle_timeout, self.max_lifetime]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(Duration::from_secs(60));
        (shortest / 2).clamp(Duration::from_secs(1), Duration::from_secs(30))
    }
}

/// Close what is past its idle timeout or lifetime, keeping `min_connections` idle ones, then open
/// connections up to the minimum. Returns how many were closed.
pub async fn maintain_once(pool: &Pool, settings: &PoolSettings) -> usize {
    let min = settings.min_connections as usize;
    let mut kept = 0usize;
    let result = pool.retain(|_, metrics| {
        if settings.max_lifetime.is_some_and(|max| metrics.age() > max) {
            return false;
        }
        if settings
            .idle_timeout
            .is_some_and(|max| metrics.last_used() > max)
            && kept >= min
        {
            return false;
        }
        kept += 1;
        true
    });
    let closed = result.removed.len();
    drop(result);
    let size = pool.status().size;
    if size < min {
        let mut held = Vec::with_capacity(min - size);
        for _ in size..min {
            match pool.get().await {
                Ok(conn) => held.push(conn),
                Err(e) => {
                    tracing::warn!(error = %e, "the pool could not open its minimum connections");
                    break;
                }
            }
        }
    }
    closed
}

/// Start the task that enforces `min_connections`, `idle_timeout` and `max_lifetime` on `pool`.
///
/// It holds the pool weakly and ends when the pool is dropped or closed. Does nothing when the
/// settings need no maintenance or no Tokio runtime is running.
pub fn spawn_maintenance(pool: &Pool, settings: &PoolSettings) {
    if !settings.needs_maintenance() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let weak: WeakPool = pool.weak();
    let settings = settings.clone();
    handle.spawn(async move {
        let mut tick = tokio::time::interval(settings.maintenance_interval());
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(pool) = weak.upgrade() else { return };
            if pool.is_closed() {
                return;
            }
            maintain_once(&pool, &settings).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_behaviour_before_the_settings() {
        let s = PoolSettings::default();
        assert_eq!(s.max_connections, 16);
        assert_eq!(s.acquire_timeout, Duration::from_secs(30));
        assert_eq!(s.statement_timeout_ms, 0);
        assert!(s.validate().is_ok());
        assert!(!s.needs_maintenance());
    }

    #[test]
    fn every_bound_names_its_key() {
        let bad = |f: fn(&mut PoolSettings), key: &str| {
            let mut s = PoolSettings::default();
            f(&mut s);
            assert_eq!(s.validate().unwrap_err().key, key);
        };
        bad(|s| s.max_connections = 1, "database.pool.maxConnections");
        bad(
            |s| s.max_connections = 65_536,
            "database.pool.maxConnections",
        );
        bad(|s| s.min_connections = 17, "database.pool.minConnections");
        bad(
            |s| s.acquire_timeout = Duration::ZERO,
            "database.pool.acquireTimeoutMs",
        );
        bad(
            |s| s.idle_timeout = Some(Duration::from_millis(MAX_DURATION_MS + 1)),
            "database.pool.idleTimeoutMs",
        );
        bad(
            |s| s.max_lifetime = Some(Duration::from_millis(MAX_DURATION_MS + 1)),
            "database.pool.maxLifetimeMs",
        );
        bad(
            |s| s.statement_timeout_ms = MAX_STATEMENT_TIMEOUT_MS + 1,
            "database.statementTimeoutMs",
        );
    }

    #[test]
    fn the_interval_follows_the_shortest_limit() {
        let mut s = PoolSettings::default();
        assert_eq!(s.maintenance_interval(), Duration::from_secs(30));
        s.idle_timeout = Some(Duration::from_secs(10));
        assert_eq!(s.maintenance_interval(), Duration::from_secs(5));
        s.max_lifetime = Some(Duration::from_millis(500));
        assert_eq!(s.maintenance_interval(), Duration::from_secs(1));
    }
}
