//! Keeping an agent process's secrets from its own children, beyond the names it hides from them.
//!
//! The checks and commands of a run of the coder, and the commands of the MCP servers
//! of any agent folder, are processes of the agent's user, and a process of a user can read
//! `/proc/<pid>/environ` of another of the same user. [`make_non_dumpable`] closes that door for
//! the process itself (Linux). `adam-agent` calls it first, for every profile.

/// What asking the kernel for a non-dumpable process came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dumps {
    /// The kernel took it: no core file, and no process of the same user reads this one's memory or
    /// environment through `/proc`.
    Closed,
    /// The system has no such setting (not Linux): the process is as it was.
    Unsupported,
    /// Linux refused: the process is as it was.
    Refused,
}

impl Dumps {
    /// One log line, once the logger exists: `forbid_dumps` runs before it, so the outcome waits.
    pub fn log(self) {
        match self {
            Self::Closed => tracing::info!(
                "the process is non-dumpable: its memory and environment are not readable from /proc by its children"
            ),
            Self::Unsupported => {
                tracing::info!("this system has no non-dumpable setting: nothing to do");
            }
            Self::Refused => tracing::warn!("cannot make the process non-dumpable"),
        }
    }
}

/// Make the process **non-dumpable** (`PR_SET_DUMPABLE` 0, through `adam-leaf`, which holds the safe
/// call, so the crate stays `forbid(unsafe_code)`): `/proc/<pid>/environ`, `/proc/<pid>/mem` and ptrace
/// of this process are then refused to every process of the same user that lacks `CAP_SYS_PTRACE`,
/// which is what the children of a run are (the chart drops every capability). Without it,
/// `cat /proc/<agent pid>/environ` in a repository's test script would give them every secret of this
/// process (`GITHUB_TOKEN`, `MODEL_API_KEY`, the keys an MCP server reads) that hiding names cannot
/// reach, and a read of its memory would give them the process's leaf key (ADR 0109 decision 2). The
/// setting is inherited by `fork` and reset by `exec`, so the children themselves stay ordinary
/// processes. A failure is not fatal: the process is then as it was.
///
/// Call it first thing in `main`, before the leaf's key is made; it logs nothing, so call
/// [`Dumps::log`] once the logger is up.
#[must_use]
pub fn forbid_dumps() -> Dumps {
    match adam_leaf::forbid_memory_dumps() {
        Ok(true) => Dumps::Closed,
        Ok(false) => Dumps::Unsupported,
        Err(_) => Dumps::Refused,
    }
}

/// [`forbid_dumps`], logged. Returns whether the setting was made.
pub fn make_non_dumpable() -> bool {
    let dumps = forbid_dumps();
    dumps.log();
    dumps == Dumps::Closed
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_child_of_the_same_user_cannot_read_the_environment_of_a_non_dumpable_process() {
        if rustix::process::geteuid().is_root() {
            // `CAP_SYS_PTRACE` reads it anyway: the guarantee is for the users a run's children are.
            return;
        }
        let read = || {
            std::process::Command::new("sh")
                .args(["-c", "cat /proc/$PPID/environ >/dev/null 2>&1"])
                .status()
                .unwrap()
                .success()
        };
        assert!(read(), "a same-user child reads it before");
        assert!(make_non_dumpable());
        assert!(!read(), "and cannot after");
    }
}
