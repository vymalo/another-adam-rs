//! Per-run git worktrees, push and pull requests for coding agents.
//!
//! * [`Workspaces`] keeps one shared bare mirror per repository and hands each
//!   run an isolated [`Worktree`] on its own `agent/<run>` branch.
//! * A worktree can be inspected ([`Worktree::status`], [`Worktree::diff_stat`]),
//!   committed ([`Worktree::commit_all`]) and pushed ([`Worktree::push`]).
//! * A [`CodeHost`] (`adam_code_host_github::GitHub`, in its own crate) turns the pushed branch into a pull request,
//!   idempotently.
//! * [`GitCredentials`] supplies the token ([`ScopedToken`] for one host,
//!   [`StaticToken`] for any). [`Workspaces::allow_hosts`] and
//!   [`Workspaces::allow_local`] decide which repository URLs are accepted at
//!   all, so a token only ever goes to a host the operator named. The
//!   token reaches `git` only through the environment of a single invocation:
//!   never in a remote URL, `.git/config`, logs or error messages.
//!
//! git is the durable artifact: a run's result is a pushed branch and a PR.
//! The crate shells out to the `git` CLI so that worktrees, mirrors and
//! authentication behave exactly like the real tool.
//!
//! # Swapping implementations
//!
//! The traits ([`GitCredentials`], [`CodeHost`]) and the credentials that
//! need no network ([`StaticToken`], [`ScopedToken`]) live in this crate.
//! Nothing implementation-specific appears in a trait signature. The GitHub
//! adapter (the REST client and the GitHub App credentials) is the crate
//! `adam-code-host-github`, so this crate compiles neither `reqwest` nor a TLS
//! provider. The `test-util` feature adds `MemoryCodeHost`, an in-memory
//! [`CodeHost`] for tests.
//!
//! ```no_run
//! # async fn demo(host: impl adam_workspace::CodeHost) -> Result<(), adam_workspace::WorkspaceError> {
//! use std::sync::Arc;
//! use adam_workspace::*;
//!
//! let creds = Arc::new(StaticToken::from_env("GITHUB_TOKEN")?);
//! let workspaces = Workspaces::new("/data/workspaces".into(), creds.clone());
//! let repo = RepoRef::new("https://github.com/owner/repo", "main");
//!
//! let wt = workspaces.prepare(&repo, "018f3a2b-7c1d-7000-8000-000000000001").await?;
//! // ... the agent edits files under wt.path() ...
//! let me = GitIdentity::new("adam", "adam@example.com");
//! if wt.commit_all("fix the thing", &me).await?.is_some() {
//!     wt.push().await?;
//!     let pr = host
//!         .open_pull_request(NewPullRequest {
//!             repo: repo.clone(),
//!             head: wt.branch().to_owned(),
//!             title: "Fix the thing".into(),
//!             body: "Automated change.".into(),
//!             draft: true,
//!         })
//!         .await?;
//!     println!("{}", pr.url);
//! }
//! # Ok(()) }
//! ```

#![warn(missing_docs)]

mod code_host;
mod confine;
mod credentials;
pub mod devcontainer;
mod disk;
mod environment;
mod error;
mod git;
mod git_env;
mod git_gate;
mod mirror_config;
mod person;
mod repo;
mod run_workspace;
pub mod safe_fs;
#[cfg(feature = "test-util")]
pub mod testing_sandbox;
#[cfg(feature = "test-util")]
pub mod testing_stdio;
mod variables;
mod workspace;
mod worktree;

#[cfg(feature = "test-util")]
pub use code_host::MemoryCodeHost;
pub use code_host::{
    Checks, CodeHost, CreatedRepository, DynCodeHost, MergeMethod, MergePullRequest,
    MergedPullRequest, NewPullRequest, NewRepository, NewSignedCommit, OwnerKind, PullRequest,
    PullRequestStatus, TreeChange, TreeChangeKind,
};
pub use confine::{
    Confine, ConfineError, Confined, Confinement, DynConfine, Ended, Enforcement, Isolation,
    NoConfine, ProcessLimits, Stopped, human_bytes,
};
#[cfg(any(test, feature = "test-util"))]
pub use confine::{SpyCall, SpyConfine, SpyHost};
pub use credentials::{DynGitCredentials, GitCredentials, HostScoped, ScopedToken, StaticToken};
pub use disk::{DiskBudget, DiskSpace, FreeSpace, HostDisk, Sweep};
pub use environment::{
    BACKGROUND_PREFIX, DENIED_ENV, DynEnvironment, EnvDescription, EnvError, EnvKind, EnvProgress,
    EnvSession, EnvStep, EnvStepState, Environment, ExecHook, ExecHookError, ExecId, ExecSpec,
    HidingEnvironment, HidingHook, HookedEnvironment, Local, LocalSession, NoProgress,
    PreparedCommand, Program, SandboxShape, exec_id_for, login_shell,
};
pub use error::{WorkspaceError, WorkspaceResult};
pub use git::{
    CappedOutput, GitPin, GitSandbox, HostConfine, HostGitRefused, LOCAL_TIMEOUT, LocalGit,
    LocalOutput, NETWORK_TIMEOUT,
};
pub use git_env::{GIT_INHERITED_ENV, confine_git_env};
pub use git_gate::govern_git;
pub use person::{MirrorScope, PersonLabel};
pub use repo::{RepoLocation, RepoRef};
pub use run_workspace::{Collision, CopyReport, RunWorkspace, Scratch, Slot, SlotKind, copy_into};
pub use safe_fs::SlotDir;
pub use variables::{
    MAX_NAME_BYTES, MAX_VARIABLE_BYTES, MAX_VARIABLES, RepositoryVariables, ReservedVariables,
};
pub use workspace::{MirrorSweep, Workspaces};
pub use worktree::{
    BaseCheckout, ChangedFile, FileChange, FileStatus, GitIdentity, MirrorLock, Worktree,
};
