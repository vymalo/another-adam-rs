//! What a person may do on a repository, asked before the coder clones or pushes (ADR 0072, the
//! second slice).
//!
//! The coder works with the credential of the GitHub App. That credential reaches more than the
//! person does, so before a clone (read) or a push (write) the coder asks GitHub, **as the person**,
//! whether the person may. The person's token is leased from the orchestrator
//! ([`LeaseSource`]), used for that one question ([`RepoAccess`]) and kept in memory until it
//! ends. Any doubt is a refusal: a lease that is refused, a host that cannot be reached, a person
//! who is not known, an assertion that is gone. **Nothing falls back to the App's own credential.**
//!
//! The crate holds no HTTP client: the two ports are traits. The HTTP lease is in
//! `adam_service`, and the GitHub question is in `adam_code_host_github`.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_cell::Cell;
use adam_error::{Classify, ErrorClass};
use async_trait::async_trait;
use jiff::Timestamp;
use secrecy::SecretString;

use crate::keys::{Clock, SystemClock};

/// How many persons' assertions are held at once. A person is held until their assertion ends, so
/// the bound is a guard against a flood of messages and not a limit anyone meets.
pub const MAX_HELD: usize = 1024;

/// A lease is renewed this long before it ends, so that a token is never used in its last seconds.
pub const RENEW_BEFORE: Duration = Duration::from_secs(30);

/// What the person is to be allowed to do on the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Clone, fetch, read.
    Read,
    /// Push a branch, publish.
    Write,
}

impl Need {
    /// The word for a sentence: `read` or `write`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

/// A lease of the person's GitHub token: the token and when it ends. `Debug` prints neither.
#[derive(Clone)]
pub struct Lease {
    token: SecretString,
    expires_at: Timestamp,
}

impl Lease {
    /// A lease of `token` that ends at `expires_at`.
    pub fn new(token: SecretString, expires_at: Timestamp) -> Self {
        Self { token, expires_at }
    }

    /// The token. Only the question to GitHub reads it.
    pub fn token(&self) -> &SecretString {
        &self.token
    }

    /// When the lease ends.
    pub fn expires_at(&self) -> Timestamp {
        self.expires_at
    }

    fn usable_at(&self, now: Timestamp) -> bool {
        now.as_second() + i64::try_from(RENEW_BEFORE.as_secs()).unwrap_or(0)
            < self.expires_at.as_second()
    }
}

impl fmt::Debug for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lease").finish_non_exhaustive()
    }
}

/// Why the orchestrator did not hand a token over. The text holds no token, key or URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LeaseError {
    /// `401` or `403`: the key or the assertion is not accepted.
    #[error("the orchestrator refused to lease the person's GitHub access")]
    Refused,
    /// `409 job_over`: the job is not the thread's current one, or the thread is finished.
    #[error("the job this message started is over")]
    JobOver,
    /// `404 not_linked`: the person has not linked a GitHub account.
    #[error("the person has not linked a GitHub account")]
    NotLinked,
    /// `409 needs_relink`: the person has to authorize GitHub again.
    #[error("the person has to link their GitHub account again")]
    NeedsRelink,
    /// `5xx`, a timeout, a transport failure or an answer that is not the contract's.
    #[error("the person's GitHub access cannot be leased right now")]
    Unavailable,
}

impl Classify for LeaseError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Refused => ErrorClass::Unauthenticated,
            Self::JobOver | Self::NeedsRelink => ErrorClass::Rejected,
            Self::NotLinked => ErrorClass::NotFound,
            Self::Unavailable => ErrorClass::Transient,
        }
    }
}

/// Where the person's token comes from: the orchestrator's lease route in a deployment, a double
/// in a test.
#[async_trait]
pub trait LeaseSource: Send + Sync {
    /// Redeem one lease for the job of `thread`, with the `assertion` of the job's message.
    ///
    /// # Errors
    ///
    /// [`LeaseError`]. The implementation never puts the assertion, the token or its own key in
    /// an error or a log.
    async fn redeem(&self, thread: &str, assertion: &SecretString) -> Result<Lease, LeaseError>;
}

/// Why the question to GitHub had no answer. The text holds no token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RepoAccessError {
    /// GitHub cannot be reached, was too slow, or answered something the question cannot read.
    #[error("GitHub cannot be asked right now")]
    Unreachable,
    /// GitHub does not accept the token (`401`).
    #[error("GitHub does not accept the person's token")]
    TokenRejected,
}

impl Classify for RepoAccessError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unreachable => ErrorClass::Transient,
            Self::TokenRejected => ErrorClass::Unauthenticated,
        }
    }
}

/// The question to the code host: may the holder of `token` do `need` on `owner/name`?
#[async_trait]
pub trait RepoAccess: Send + Sync {
    /// `Ok(true)` when the host says the person may; `Ok(false)` when it says they may not, or
    /// that it does not know the repository (the same answer: a repository a person cannot see is
    /// not told apart from one that is not there).
    ///
    /// # Errors
    ///
    /// [`RepoAccessError`] when the host gives no answer. The caller refuses.
    async fn may(
        &self,
        token: &SecretString,
        owner: &str,
        name: &str,
        need: Need,
    ) -> Result<bool, RepoAccessError>;
}

/// Why the coder does not clone or push. The sentence is for the person and the model: it never
/// names the token, the key or the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AccessRefusal {
    /// The run has no verified person.
    #[error("no verified person is behind this run, so their GitHub access cannot be checked")]
    NoPerson,
    /// The assertion of the person's message is not held here (a process that started after the
    /// message, or another process of a split deployment) or has ended.
    #[error(
        "the person's access cannot be checked now: the assertion of their message is gone, ask them to send the message again"
    )]
    NoAssertion,
    /// The lease was not given.
    #[error("{0}")]
    Lease(LeaseError),
    /// GitHub gave no answer.
    #[error("{0}")]
    Host(RepoAccessError),
    /// GitHub says the person may not.
    #[error("the person may not {} this repository", .0.as_str())]
    NotAllowed(Need),
}

impl Classify for AccessRefusal {
    fn class(&self) -> ErrorClass {
        match self {
            Self::NoPerson | Self::NoAssertion => ErrorClass::Unauthenticated,
            Self::Lease(error) => error.class(),
            Self::Host(error) => error.class(),
            Self::NotAllowed(_) => ErrorClass::Rejected,
        }
    }
}

/// The assertion of a person's newest message, held in memory for the lease: what
/// [`PersonGate::read_with_ticket`](crate::PersonGate::read_with_ticket) returns beside the
/// person. `Debug` prints none of it.
pub struct Ticket {
    pub(crate) sub: String,
    pub(crate) thread: String,
    pub(crate) expires_at: i64,
    pub(crate) assertion: SecretString,
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket").finish_non_exhaustive()
    }
}

struct Held {
    thread: String,
    expires_at: i64,
    assertion: SecretString,
    lease: Option<Lease>,
}

/// The access check of one agent: the lease source, the question to the host, and the assertions
/// of the persons it works for. See the module comment.
pub struct PersonAccess {
    leases: Arc<dyn LeaseSource>,
    host: Arc<dyn RepoAccess>,
    clock: Arc<dyn Clock>,
    held: Cell<HashMap<String, Held>>,
}

impl fmt::Debug for PersonAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersonAccess").finish_non_exhaustive()
    }
}

impl PersonAccess {
    /// An access check that leases from `leases` and asks `host`, timed by the system clock.
    pub fn new(leases: Arc<dyn LeaseSource>, host: Arc<dyn RepoAccess>) -> Self {
        Self::with_clock(leases, host, Arc::new(SystemClock))
    }

    /// As [`new`](Self::new), timed by `clock` (a test's).
    pub fn with_clock(
        leases: Arc<dyn LeaseSource>,
        host: Arc<dyn RepoAccess>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            leases,
            host,
            clock,
            held: Cell::new(HashMap::new()),
        }
    }

    /// Keep the assertion of a person's newest message until it ends. A newer message of the same
    /// person replaces the older one and drops the lease of the older one. Never written anywhere.
    pub fn hold(&self, ticket: Ticket) {
        let now = self.clock.now().as_second();
        self.held.with(|held| {
            held.retain(|_, entry| entry.expires_at > now);
            if held.len() >= MAX_HELD && !held.contains_key(&ticket.sub) {
                // Full of persons whose assertions are still good: the newcomer is not held, and is
                // refused at its first check, which is the safe side.
                return;
            }
            held.insert(
                ticket.sub,
                Held {
                    thread: ticket.thread,
                    expires_at: ticket.expires_at,
                    assertion: ticket.assertion,
                    lease: None,
                },
            );
        });
    }

    /// Whether the person `sub` may do `need` on `owner/name`.
    ///
    /// # Errors
    ///
    /// [`AccessRefusal`] for every way the answer is not a yes. Nothing is cloned or pushed.
    pub async fn check(
        &self,
        sub: &str,
        owner: &str,
        name: &str,
        need: Need,
    ) -> Result<(), AccessRefusal> {
        let lease = self.lease_of(sub).await?;
        match self.host.may(lease.token(), owner, name, need).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(AccessRefusal::NotAllowed(need)),
            Err(RepoAccessError::TokenRejected) => {
                // The token may have been revoked inside its lease: forget it, so the next check
                // leases again. This one is refused.
                self.held.with(|held| {
                    if let Some(entry) = held.get_mut(sub) {
                        entry.lease = None;
                    }
                });
                Err(AccessRefusal::Host(RepoAccessError::TokenRejected))
            }
            Err(error) => Err(AccessRefusal::Host(error)),
        }
    }

    async fn lease_of(&self, sub: &str) -> Result<Lease, AccessRefusal> {
        let now = self.clock.now();
        let found = self.held.with(|held| {
            let entry = held.get(sub)?;
            if entry.expires_at <= now.as_second() {
                return None;
            }
            Some(
                match entry.lease.as_ref().filter(|lease| lease.usable_at(now)) {
                    Some(lease) => Found::Leased(lease.clone()),
                    None => Found::Redeem(entry.thread.clone(), entry.assertion.clone()),
                },
            )
        });
        let (thread, assertion) = match found.ok_or(AccessRefusal::NoAssertion)? {
            Found::Leased(lease) => return Ok(lease),
            Found::Redeem(thread, assertion) => (thread, assertion),
        };
        let lease = self.leases.redeem(&thread, &assertion).await?;
        // A lease that is already over, or about to be, is no lease.
        if !lease.usable_at(self.clock.now()) {
            return Err(AccessRefusal::Lease(LeaseError::Unavailable));
        }
        self.held.with(|held| {
            // Kept only for the message it was leased for: a newer message replaced the entry.
            if let Some(entry) = held.get_mut(sub)
                && entry.thread == thread
            {
                entry.lease = Some(lease.clone());
            }
        });
        Ok(lease)
    }
}

enum Found {
    Leased(Lease),
    Redeem(String, SecretString),
}

impl From<LeaseError> for AccessRefusal {
    fn from(error: LeaseError) -> Self {
        Self::Lease(error)
    }
}

impl From<RepoAccessError> for AccessRefusal {
    fn from(error: RepoAccessError) -> Self {
        Self::Host(error)
    }
}
