//! The GitHub adapter of [`adam_workspace`]'s code-host ports.
//!
//! * [`GitHub`] is a [`CodeHost`](adam_workspace::CodeHost) over the GitHub (and GitHub Enterprise)
//!   REST API: pull requests, repositories, checks and merges.
//! * [`GitHubApp`] is a [`GitCredentials`](adam_workspace::GitCredentials) that signs the JWT of a
//!   GitHub App ([`AppKey`]) and trades it for the installation token of a repository's owner.
//!
//! * [`GitHubRepoAccess`] is an [`adam_person::RepoAccess`]: what a person's own token may do on a
//!   repository, asked before the coder clones or pushes (ADR 0072).
//!
//! The ports (`CodeHost`, `GitCredentials`, `StaticToken`, `ScopedToken`, `MemoryCodeHost`) stay in
//! `adam-workspace`, which compiles neither `reqwest` nor a TLS provider. A crate that opens pull
//! requests depends on this one; a crate that only uses worktrees does not.
//!
//! ```no_run
//! # fn demo() -> Result<(), adam_workspace::WorkspaceError> {
//! use std::sync::Arc;
//! use adam_code_host_github::GitHub;
//! use adam_workspace::StaticToken;
//!
//! let creds = Arc::new(StaticToken::from_env("GITHUB_TOKEN")?);
//! let host = GitHub::new(creds)?; // a `CodeHost`
//! # let _ = host;
//! # Ok(()) }
//! ```

#![warn(missing_docs)]

mod github;
mod github_app;
mod person_access;
#[cfg(feature = "test-util")]
pub mod testing;

pub use github::GitHub;
pub use github_app::{
    AppKey, AppOwners, BotIdentity, GitHubApp, Installation, MAX_CACHED_INSTALLATIONS,
};
pub use person_access::GitHubRepoAccess;
