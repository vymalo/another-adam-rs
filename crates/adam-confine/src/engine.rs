//! The **engine process** profile: Landlock and seccomp for the content process of a browser engine, applied by the process to
//! itself.
//!
//! A content process renders pages from the network, so it is assumed to be taken over some day. What it may still do is what
//! its own IPC needs and nothing more:
//!
//! | Layer | What it holds |
//! |---|---|
//! | `no_new_privs` | no setuid program, no file capability |
//! | Landlock | files by path: the read-only paths of the [`Profile`], the read-write ones (the folder of its IPC socket, a scratch folder), nothing else, so not the home folder; no TCP; from ABI 6, no abstract unix socket and no signal to a process outside |
//! | seccomp ([`crate::seccomp::build_engine`]) | an allow list: unix sockets (`connect`, `sendmsg`/`recvmsg` with `SCM_RIGHTS`, `socketpair`), shared memory, threads; no other socket domain, no process (`execve`, `fork`, `clone` that is not a thread), no namespace, mount, `ptrace` or `kill` |
//!
//! It is the same wall as the command sandbox ([`crate::sandbox`]) but made **by the process for itself**, because an engine
//! starts its content processes itself and cannot be started through `adam-sandbox-exec`, and because the command filter denies
//! the unix sockets that an engine's IPC is made of. The host's namespaces (`bwrap`) are the host's to make, around the process.
//!
//! ```no_run
//! use adam_confine::engine::{apply, Profile};
//!
//! // First thing in the content process, before it starts a thread:
//! let profile = Profile::system()
//!     .read("/opt/app/bin")                   // its own executable and libraries
//!     .read_write("/run/app/ipc-1234");       // the folder of the IPC socket it connects to
//! let applied = apply(&profile)?;
//! assert!(applied.landlock_abi >= 1);
//! # Ok::<(), adam_confine::engine::Error>(())
//! ```
//!
//! Both layers apply to the calling thread and to every thread and process it starts afterwards, and cannot be undone. Call
//! [`apply`] **before the first thread**. It fails closed: when Landlock or seccomp is missing it returns an error and applies
//! nothing that it could not complete, and the caller must end the process rather than run it bare.

use std::fmt;
use std::path::PathBuf;

use crate::helper::{self, DEVICE, READ};

/// What a file in a read-write folder may be asked: read, write, truncate, create and remove a regular file. Never execute, no
/// directory, link, device or socket made.
const READ_WRITE: u64 = helper::FS_READ_FILE
    | helper::FS_READ_DIR
    | helper::FS_WRITE_FILE
    | helper::FS_TRUNCATE
    | helper::FS_MAKE_REG
    | helper::FS_REMOVE_FILE;

/// The paths an engine process may touch.
#[derive(Debug, Clone, Default)]
pub struct Profile {
    read: Vec<PathBuf>,
    read_write: Vec<PathBuf>,
    device: Vec<PathBuf>,
}

impl Profile {
    /// A profile that grants nothing: the process could not even load a library.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The paths an engine process reads on a standard Linux system: the system's libraries and programs, the font and locale
    /// configuration, `/dev/urandom` and `/dev/null`, its own `/proc/self`, and the processor and memory facts the runtime asks
    /// for. All read-only (`/dev/null` also writable). A path that is not on the machine is skipped. No home folder, no `/etc`
    /// beyond the three entries named, no `/run`, no `/tmp`.
    #[must_use]
    pub fn system() -> Self {
        let mut p = Self::new();
        for path in [
            "/usr",
            "/lib",
            "/lib32",
            "/lib64",
            "/libx32",
            "/bin",
            "/sbin",
            "/etc/fonts",
            "/etc/ld.so.cache",
            "/etc/localtime",
            "/proc/self",
            "/proc/cpuinfo",
            "/proc/meminfo",
            "/sys/devices/system/cpu",
            "/sys/fs/cgroup",
            "/dev/urandom",
        ] {
            p.read.push(PathBuf::from(path));
        }
        p.device.push(PathBuf::from("/dev/null"));
        p
    }

    /// Allows reading the files beneath `path` (a file or a folder).
    #[must_use]
    pub fn read(mut self, path: impl Into<PathBuf>) -> Self {
        self.read.push(path.into());
        self
    }

    /// Allows reading, writing, creating and removing files beneath the folder `path`: the one place the process writes.
    #[must_use]
    pub fn read_write(mut self, path: impl Into<PathBuf>) -> Self {
        self.read_write.push(path.into());
        self
    }
}

/// What [`apply`] put in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    /// The Landlock ABI of this kernel (at least 1; 4 adds the TCP rights, 6 the abstract-socket and signal scopes).
    pub landlock_abi: u32,
}

/// Why the profile could not be applied: the process must not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the engine profile was not applied: {}", self.0)
    }
}

impl std::error::Error for Error {}

/// Puts `profile` on the calling thread and everything it starts: `no_new_privs`, then Landlock, then the seccomp filter (in that
/// order: the filter does not allow the Landlock calls).
///
/// # Errors
/// Landlock is not enabled in this kernel, seccomp is not available, or a call failed. The process must then end.
pub fn apply(profile: &Profile) -> Result<Applied, Error> {
    let fail = |why: String| Error(why);
    let abi = helper::landlock_abi();
    if abi == 0 {
        return Err(fail("Landlock is not available in this kernel".to_owned()));
    }
    if !helper::seccomp_available() {
        return Err(fail("seccomp is not available".to_owned()));
    }
    let program = crate::seccomp::build_engine().map_err(fail)?;
    helper::set_no_new_privs().map_err(fail)?;
    helper::restrict(
        abi,
        false,
        &[
            (&profile.read, READ),
            (&profile.read_write, READ_WRITE),
            (&profile.device, DEVICE),
        ],
    )
    .map_err(fail)?;
    helper::install_program(&program).map_err(fail)?;
    Ok(Applied { landlock_abi: abi })
}
