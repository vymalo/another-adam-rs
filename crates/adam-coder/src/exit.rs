//! How the binary ends: which exit code an error maps to.
//!
//! The binary is `serve` under an [`anyhow`] chain: every I/O step adds a `.context()`, and the
//! root cause is a typed error somewhere down the chain. [`exit_code`] walks the chain from the
//! outside in and returns the first code that fits, so a supervisor can tell a deployment that is
//! misconfigured (do not restart) from one whose database is down (restart later) from a bug. The
//! walk itself, and the codes, are those of every agent binary ([`adam_service::exit_code_with`]).
//!
//! | Code | Name | Root cause |
//! |---|---|---|
//! | 0 | | clean shutdown after a signal (not an error) |
//! | 78 | `EX_CONFIG` | `ConfigError`, `OpenAiConfigError`, [`AgentFilesError`] (a folder that cannot be read or is not the coder's), an assembly error (the files and the code disagree), or any error whose class is `Invalid` |
//! | 69 | `EX_UNAVAILABLE` | a dependency is unreachable: a `Transient`, `RateLimited` or `Conflict` error, such as Postgres |
//! | 71 | `EX_OSERR` | an [`std::io::Error`]: a listener that cannot bind, a directory that cannot be created |
//! | 70 | `EX_SOFTWARE` | `HostError` (a component of the process stopped, panicked or ended while still needed), a panicked task, or a `Corrupt` or `Internal` error |
//! | 1 | | anything else |
//!
//! The values are those of BSD `sysexits.h`, *unverified* (from memory; the header is not part of
//! this repository's sources).

use std::error::Error;

use adam::AssemblyError;
use adam_error::{Classify, ErrorClass};
use adam_workspace::{EnvError, WorkspaceError};

use crate::AgentFilesError;

pub use adam_service::{EX_CONFIG, EX_GENERAL, EX_OSERR, EX_SOFTWARE, EX_UNAVAILABLE};

/// The exit code for `err`, found by walking its chain from the outside in. See the module docs.
///
/// The walk is [`adam_service::exit_code_with`]: the errors of the service (configuration, the
/// store, the model client, the runtime, the host) are known there, and the coder adds its own
/// (a workspace, the agent files and their assembly).
pub fn exit_code(err: &anyhow::Error) -> u8 {
    adam_service::exit_code_with(err.as_ref(), class_of)
}

/// The class of `cause` when it is one of the typed errors of the coder's own steps.
fn class_of(cause: &(dyn Error + 'static)) -> Option<ErrorClass> {
    if let Some(e) = cause.downcast_ref::<WorkspaceError>() {
        return Some(e.class());
    }
    // The work environment (its tools directory that cannot be written at startup, for one).
    if let Some(e) = cause.downcast_ref::<EnvError>() {
        return Some(e.class());
    }
    // The agent files and the code disagreeing is a mistake in the deployment's files, which a
    // restart does not fix: `Invalid`, except what the assembly itself classifies otherwise.
    if let Some(e) = cause.downcast_ref::<AgentFilesError>() {
        return Some(e.class());
    }
    // The references the agent and the deployment declare (`ADAM_REFERENCES_FILE`): a mistake in the
    // deployment's files, 78.
    if let Some(e) = cause.downcast_ref::<crate::tools::ReferencesError>() {
        return Some(e.class());
    }
    // The deployment's hook programs (`ADAM_HOOKS_FILE`, ADR 0050 slice P2b): a program that cannot
    // start is a mistake of the deployment's file, 78 (its class is `Invalid`).
    if let Some(e) = cause.downcast_ref::<adam_hook_exec::Error>() {
        return Some(e.class());
    }
    // A memory folder another process holds (an agent is a single main process): `Invalid`, 78.
    if let Some(e) = cause.downcast_ref::<adam_memory::MemoryError>() {
        return Some(e.class());
    }
    cause.downcast_ref::<AssemblyError>().map(Classify::class)
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_core::StoreError;
    use adam_host::HostError;
    use adam_model_responses::ResponsesConfigError;
    use adam_service::ConfigError;
    use anyhow::Context as _;

    fn coded(e: impl Error + Send + Sync + 'static) -> u8 {
        exit_code(&anyhow::Error::from(e))
    }

    #[test]
    fn a_configuration_problem_is_78() {
        let e = ConfigError::new(vec!["DATABASE_URL is required".into()]);
        assert_eq!(
            exit_code(
                &Err::<(), _>(e)
                    .context("reading the configuration")
                    .unwrap_err()
            ),
            78
        );
        let e = ResponsesConfigError::InvalidApiKey;
        assert_eq!(
            exit_code(
                &Err::<(), _>(e)
                    .context("building the model client")
                    .unwrap_err()
            ),
            78
        );
        // A connection string the driver cannot parse is a configuration problem too.
        let e = StoreError::Backend {
            class: ErrorClass::Invalid,
            source: Box::new(std::io::Error::other("bad url")),
        };
        assert_eq!(coded(e), 78);
    }

    /// The deployment's references that clash with the agent's, or cannot be read, are a mistake of the
    /// deployment's files: 78.
    #[test]
    fn references_that_clash_or_cannot_be_read_are_78() {
        use crate::tools::{References, ReferencesError};
        let def = |name: &str| adam::agent_fs::ReferenceDef {
            name: name.into(),
            url: format!("https://github.com/acme/{name}"),
            branch: None,
            description: "d".into(),
        };
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("references.json");
        std::fs::write(
            &file,
            r#"{"references": [{"name": "design", "url": "https://github.com/acme/other", "description": "d"}]}"#,
        )
        .unwrap();
        let clash = References::load(&[def("design")], Some(&file)).unwrap_err();
        assert!(matches!(clash, ReferencesError::Clash { .. }));
        let chained = Err::<(), _>(clash)
            .context("reading the references (ADAM_REFERENCES_FILE)")
            .unwrap_err();
        assert_eq!(exit_code(&chained), 78);
        let missing = References::load(&[], Some(&dir.path().join("none.json"))).unwrap_err();
        assert_eq!(coded(missing), 78);
        let refused = ReferencesError::Refused {
            name: "design".into(),
            why: "host not allowed".into(),
        };
        assert_eq!(coded(refused), 78);
    }

    /// The deployment's hook programs (ADR 0050 slice P2b): a program that cannot start is a
    /// mistake in the deployment's file, 78. Remove the `adam_hook_exec::Error` downcast from
    /// `class_of` and this test fails: the walk reaches the error, knows no class for it, and
    /// returns 1.
    #[test]
    fn a_hook_program_that_cannot_start_is_78() {
        let e = adam_hook_exec::Error::Spawn {
            program: "no-push".into(),
            message: "No such file or directory".into(),
        };
        assert_eq!(coded(e), 78);
    }

    /// A mistake in the agent files, or the files and the code disagreeing, is the deployment's:
    /// 78, so a supervisor does not restart it. An assembly error keeps its own class otherwise.
    #[test]
    fn the_agent_files_and_their_assembly_are_78() {
        let folder = crate::AgentFilesError::Name {
            root: "/etc/adam".into(),
            file: "agent/instructions.md".into(),
            found: "other".into(),
            expected: "coder",
        };
        let chained = Err::<(), _>(folder)
            .context("reading the agent files")
            .unwrap_err();
        assert_eq!(exit_code(&chained), 78);

        let unset = AssemblyError::DuplicateTool { tool: "t".into() };
        let chained = Err::<(), _>(unset)
            .context("assembling the coder agent")
            .unwrap_err();
        assert_eq!(exit_code(&chained), 78);

        let down = AssemblyError::Mcp {
            origin: adam::Origin {
                agent: "coder".into(),
                file: "agent/mcp.json".into(),
            },
            class: ErrorClass::Transient,
            source: "connection refused".into(),
        };
        assert_eq!(coded(down), 69);
    }

    #[test]
    fn an_unreachable_dependency_is_69_even_though_an_io_error_is_the_root() {
        // Postgres refusing connections: an io::Error at the bottom, but the StoreError above it
        // is what says "unreachable", and the walk goes from the outside in.
        let io = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        let e = StoreError::unavailable(io);
        let chained = Err::<(), _>(e)
            .context("connecting to Postgres")
            .unwrap_err();
        assert_eq!(exit_code(&chained), 69);
    }

    #[test]
    fn an_os_error_is_71() {
        let io = std::io::Error::from(std::io::ErrorKind::AddrInUse);
        let e = Err::<(), _>(io)
            .context("binding 0.0.0.0:8080")
            .unwrap_err();
        assert_eq!(exit_code(&e), 71);
    }

    #[test]
    fn a_component_that_stopped_or_a_bug_is_70() {
        let ended = || HostError::EndedEarly {
            component: "a2a-server".into(),
        };
        assert_eq!(coded(ended()), 70);
        assert_eq!(coded(HostError::NothingToRun), 70);
        assert_eq!(
            coded(HostError::Panicked {
                component: "worker".into(),
                source: "boom".into(),
            }),
            70
        );
        // Whatever the component failed with, the outermost layer decides: an `io::Error` from
        // the server is not a 71, and a `Transient` store error from a worker is not a 69.
        let stopped = HostError::Stopped {
            component: "a2a-server".into(),
            source: Box::new(std::io::Error::other("accept failed")),
        };
        assert_eq!(coded(stopped), 70);
        let stopped = HostError::Stopped {
            component: "worker".into(),
            source: Box::new(StoreError::unavailable(std::io::Error::from(
                std::io::ErrorKind::ConnectionReset,
            ))),
        };
        assert_eq!(coded(stopped), 70);
        // Under a context layer too.
        let e = Err::<(), _>(ended()).context("running").unwrap_err();
        assert_eq!(exit_code(&e), 70);
        assert_eq!(
            coded(StoreError::internal(std::io::Error::other("syntax error"))),
            70
        );
        assert_eq!(
            coded(StoreError::corrupt_source(std::io::Error::other("bad row"))),
            70
        );
    }

    #[test]
    fn anything_else_is_1() {
        assert_eq!(exit_code(&anyhow::anyhow!("something odd")), 1);
        assert_eq!(coded(WorkspaceError::Auth("bad token".into())), 1);
    }

    /// The work environment is the coder's own typed error: an `Io` one is internal, a refusal is the
    /// deployment's.
    #[test]
    fn a_work_environment_error_has_the_code_of_its_class() {
        let io = EnvError::from(std::io::Error::other("disk full"));
        let chained = Err::<(), _>(io)
            .context("making the run's environment")
            .unwrap_err();
        assert_eq!(exit_code(&chained), 70);
        assert_eq!(coded(EnvError::Refused("no".into())), 78);
        assert_eq!(coded(EnvError::Unavailable("down".into())), 69);
    }

    #[tokio::test]
    async fn a_panicked_task_is_70() {
        let join = tokio::spawn(async { panic!("boom") }).await.unwrap_err();
        let e = Err::<(), _>(join)
            .context("task panicked or was cancelled")
            .unwrap_err();
        assert_eq!(exit_code(&e), 70);
    }
}
