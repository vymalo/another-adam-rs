//! What holds a command and everything it starts, so that all of it can be ended together.
//!
//! One implementation per platform, and the server touches nothing else (ADR 0114, slice 3):
//!
//! | Target | Holds the command in | Ends it with | The exit status says |
//! |---|---|---|---|
//! | Unix | a process group of its own | `SIGKILL` to the group | the code, or the signal |
//! | Windows | a Job Object (`adam-process-job`) | `TerminateJobObject`, or the job closing | the code (Windows has no signal) |
//!
//! A [`Containment`] lives as long as the command's run. On Windows, dropping it closes the job, and
//! Windows then ends every process in it: even a server that is killed leaves nothing behind.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::{Containment, exit_signal};
#[cfg(windows)]
pub(crate) use windows::{Containment, exit_signal};
