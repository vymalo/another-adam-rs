//! The Windows backend of [`Confine`](adam_workspace::Confine): one Job Object per command.
//!
//! The Win32 calls are in `adam-process-job`, which holds the only `unsafe`; this module is safe
//! code over its [`Job`]. None of it could be run where it was written (Linux): the behaviour is
//! *unverified* until the tests of this crate have run on a Windows runner (CI job `windows-test`).

use std::io;
use std::sync::Arc;

use adam_process_job::{Job, Limits, MAX_CPU_RATE, TICKS_PER_SECOND};
use adam_workspace::{
    Confine, ConfineError, Confined, Confinement, Ended, Enforcement, ProcessLimits, Stopped,
};
use async_trait::async_trait;
use tokio::process::{Child, Command};

/// A command that exits with a failure and had used this share of its memory limit, or more, was
/// stopped by the limit. Windows refuses the allocation that would pass the limit, so the peak stops
/// short of it by less than one allocation.
const MEMORY_SHARE_PERCENT: u64 = 95;

/// One Job Object per command, with the memory of the whole tree, a hard CPU rate cap, a user CPU
/// time limit, the number of processes, kill on close and the below-normal priority class.
///
/// Not enforced: the size of a file (a job has no such limit), and what a command may read, write or
/// reach. [`describe`](Confine::describe) says so.
///
/// The command must start through [`Confined::spawn`]: the process begins suspended, is put in the
/// job and only then runs, so nothing it starts is outside. A command started with
/// `Command::spawn` runs with no limit.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobLimits {
    _private: (),
}

impl JobLimits {
    /// The Job Object backend.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// The hard CPU cap for `millicores` of a machine with `cpus` logical processors, in hundredths of
/// a percent of all of them: a core and a half of four is `3750`.
fn cpu_rate(millicores: u32, cpus: usize) -> u32 {
    let cpus = u64::try_from(cpus).unwrap_or(u64::MAX).max(1);
    let rate = u64::from(millicores).saturating_mul(10) / cpus;
    u32::try_from(rate)
        .unwrap_or(MAX_CPU_RATE)
        .clamp(1, MAX_CPU_RATE)
}

/// The job limits for `limits`, or why they cannot be applied.
fn job_limits(limits: &ProcessLimits, cpus: usize) -> Result<Limits, ConfineError> {
    if limits.max_processes == Some(0) {
        return Err(ConfineError::Invalid(
            "a command needs at least one process".to_owned(),
        ));
    }
    if limits.cpu_millicores == Some(0) {
        return Err(ConfineError::Invalid(
            "a command needs some CPU: 0 millicores".to_owned(),
        ));
    }
    let mut job = Limits::new().below_normal();
    if let Some(bytes) = limits.memory {
        job = job.with_memory(bytes);
    }
    if let Some(millicores) = limits.cpu_millicores {
        job = job.with_cpu_rate(cpu_rate(millicores, cpus));
    }
    if let Some(seconds) = limits.cpu_seconds {
        job = job.with_cpu_seconds(seconds);
    }
    if let Some(n) = limits.max_processes {
        job = job.with_processes(n);
    }
    Ok(job)
}

/// Whether the job's accounting says a limit ended a command that ended as `ended`. `None` when it
/// does not say.
fn stopped_by(
    limits: &ProcessLimits,
    ended: Ended,
    user_time: u64,
    peak_memory: u64,
) -> Option<Stopped> {
    if let Some(seconds) = limits.cpu_seconds
        && user_time >= seconds.saturating_mul(TICKS_PER_SECOND)
    {
        return Some(Stopped::Cpu { seconds });
    }
    if let Some(limit) = limits.memory {
        let near = limit / 100 * MEMORY_SHARE_PERCENT;
        if ended.code != Some(0) && peak_memory >= near {
            return Some(Stopped::Memory { limit });
        }
    }
    None
}

struct Held {
    job: Job,
}

#[async_trait]
impl Confinement for Held {
    async fn stop(&self) {
        if let Err(e) = self.job.terminate() {
            tracing::warn!(error = %e, "cannot end the job of a command");
        }
    }

    async fn finish(&self, limits: &ProcessLimits, ended: Ended) -> Option<Stopped> {
        let used = self.job.accounting().ok()?;
        stopped_by(limits, ended, used.user_time, used.peak_memory)
    }

    fn spawn(&self, cmd: &mut Command) -> Option<io::Result<Child>> {
        Some(self.job.spawn(cmd))
    }
}

impl Confine for JobLimits {
    fn confine(&self, cmd: &mut Command, limits: &ProcessLimits) -> Result<Confined, ConfineError> {
        // The job does not touch `cmd` now: `Held::spawn` starts it suspended and puts it in the job.
        let _ = cmd;
        let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let job = Job::with_limits(&job_limits(limits, cpus)?).map_err(|e| {
            if e.kind() == io::ErrorKind::InvalidInput {
                ConfineError::Invalid(e.to_string())
            } else {
                ConfineError::Unavailable(format!("cannot make a Job Object: {e}"))
            }
        })?;
        Ok(Confined::held(*limits, Arc::new(Held { job })))
    }

    fn describe(&self) -> Enforcement {
        Enforcement::Partial(vec!["file size"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn a_core_and_a_half_of_four_is_three_eighths() {
        assert_eq!(cpu_rate(1500, 4), 3750);
        assert_eq!(cpu_rate(100_000, 4), MAX_CPU_RATE);
        assert_eq!(cpu_rate(1, 64), 1);
    }

    #[test]
    fn every_limit_reaches_the_job() {
        let limits = ProcessLimits::new()
            .with_memory(256 * MIB)
            .with_cpu_millicores(2000)
            .with_cpu_seconds(30)
            .with_max_processes(16)
            .with_file_size(1);
        let job = job_limits(&limits, 4).unwrap();
        assert_eq!(job.memory, Some(256 * MIB));
        assert_eq!(job.cpu_rate, Some(5000));
        assert_eq!(job.cpu_seconds, Some(30));
        assert_eq!(job.processes, Some(16));
        assert!(job.below_normal);
    }

    #[test]
    fn a_value_windows_cannot_take_is_invalid() {
        for limits in [
            ProcessLimits::new().with_max_processes(0),
            ProcessLimits::new().with_cpu_millicores(0),
        ] {
            assert!(matches!(
                job_limits(&limits, 4),
                Err(ConfineError::Invalid(_))
            ));
        }
    }

    #[test]
    fn cpu_time_past_the_limit_is_cpu() {
        let limits = ProcessLimits::new().with_cpu_seconds(2);
        let ended = Ended {
            code: Some(1),
            signal: None,
        };
        assert_eq!(
            stopped_by(&limits, ended, 2 * TICKS_PER_SECOND, 0),
            Some(Stopped::Cpu { seconds: 2 })
        );
        assert_eq!(stopped_by(&limits, ended, TICKS_PER_SECOND, 0), None);
    }

    #[test]
    fn a_failure_at_the_memory_limit_is_memory_and_a_success_or_a_small_one_is_not() {
        let limits = ProcessLimits::new().with_memory(100 * MIB);
        let failed = Ended {
            code: Some(1),
            signal: None,
        };
        let fine = Ended {
            code: Some(0),
            signal: None,
        };
        assert_eq!(
            stopped_by(&limits, failed, 0, 99 * MIB),
            Some(Stopped::Memory { limit: 100 * MIB })
        );
        assert_eq!(stopped_by(&limits, fine, 0, 99 * MIB), None);
        assert_eq!(stopped_by(&limits, failed, 0, 10 * MIB), None);
    }

    #[test]
    fn describe_names_the_file_size() {
        assert_eq!(
            JobLimits::new().describe(),
            Enforcement::Partial(vec!["file size"])
        );
    }
}
