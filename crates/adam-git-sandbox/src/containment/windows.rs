//! Windows: a Job Object, ended with `TerminateJobObject` or by closing it.

use std::io;
use std::process::ExitStatus;

use adam_process_job::Job;
use tokio::process::{Child, Command};

/// The Job Object of a command: the command and everything it starts are in it.
#[derive(Debug)]
pub(crate) struct Containment {
    job: Job,
}

impl Containment {
    /// Start `command` in a job of its own. It is in the job before it runs, so nothing it starts
    /// is outside.
    pub(crate) fn start(command: &mut Command) -> io::Result<(Child, Self)> {
        let job = Job::new()?;
        let child = job.spawn(command)?;
        Ok((child, Self { job }))
    }

    /// End every process in the job; a job with none is fine.
    pub(crate) fn kill(&self) {
        if let Err(e) = self.job.terminate() {
            tracing::warn!(error = %e, "cannot end a job");
        }
    }
}

/// Windows has no signal: a command ends with a code.
pub(crate) fn exit_signal(_status: &ExitStatus) -> Option<i32> {
    None
}
