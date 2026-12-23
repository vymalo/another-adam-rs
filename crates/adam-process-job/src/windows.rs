//! The Windows calls: the job, the process put in it before it runs, the job ended.
//!
//! This is the only module of the crate with `unsafe`. Each block says what it relies on. None of
//! it could be run where this was written (Linux), so the Windows behaviour is *unverified* until
//! the tests of this crate have run on a Windows runner (CI job `windows-test`).

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};

use tokio::process::{Child, Command};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE,
    JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_JOB_TIME, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PRIORITY_CLASS, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectCpuRateControlInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread, ResumeThread,
    THREAD_SUSPEND_RESUME,
};

/// Units of the job's CPU time in a second: it counts in hundreds of nanoseconds.
pub const TICKS_PER_SECOND: u64 = 10_000_000;

/// The exit code of a process that the job ended.
const KILLED: u32 = 1;

/// The most a job's CPU rate may be: the whole of every processor, in hundredths of a percent.
pub const MAX_CPU_RATE: u32 = 10_000;

/// What a job holds its processes to, besides ending them when it is closed. A field left `None`
/// (or `false`) is not limited. Built with [`Limits::new`] and the `with_` methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Limits {
    /// The memory all the processes of the job may commit together, in bytes (`JobMemoryLimit`).
    pub memory: Option<u64>,
    /// A hard cap on the CPU of the whole job, in hundredths of a percent of all processors
    /// (`10_000` is all of them). A command over it is slowed, never stopped.
    pub cpu_rate: Option<u32>,
    /// The user-mode CPU time the whole job may use, in seconds. Past it Windows ends the job, at
    /// its next periodic check: the interval is not documented, so a job runs for some seconds past
    /// the limit.
    pub cpu_seconds: Option<u64>,
    /// The processes the job may have alive at once, the first one included.
    pub processes: Option<u32>,
    /// Run the processes at the below-normal priority class.
    pub below_normal: bool,
}

impl Limits {
    /// No limit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The memory of the whole job, in bytes.
    #[must_use]
    pub fn with_memory(mut self, bytes: u64) -> Self {
        self.memory = Some(bytes);
        self
    }

    /// The hard CPU cap, in hundredths of a percent (`1..=`[`MAX_CPU_RATE`]).
    #[must_use]
    pub fn with_cpu_rate(mut self, rate: u32) -> Self {
        self.cpu_rate = Some(rate);
        self
    }

    /// The CPU time of the whole job, in seconds.
    #[must_use]
    pub fn with_cpu_seconds(mut self, seconds: u64) -> Self {
        self.cpu_seconds = Some(seconds);
        self
    }

    /// The processes alive at once.
    #[must_use]
    pub fn with_processes(mut self, n: u32) -> Self {
        self.processes = Some(n);
        self
    }

    /// The below-normal priority class.
    #[must_use]
    pub fn below_normal(mut self) -> Self {
        self.below_normal = true;
        self
    }
}

/// What a job has used so far, read from Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Accounting {
    /// The processes alive now.
    pub active_processes: u32,
    /// The user-mode CPU time of every process the job had, in hundreds of nanoseconds.
    pub user_time: u64,
    /// The most memory the job had committed at one time, in bytes.
    pub peak_memory: u64,
}

/// A Job Object that ends every process in it when it is closed or [terminated](Self::terminate).
///
/// Dropping the value closes the only handle of the job, and Windows then ends every process in it.
/// So a command and what it started die with the server that holds the job, even when the server
/// itself is killed. The handle is not inheritable, so no child holds the job.
#[derive(Debug)]
pub struct Job {
    handle: OwnedHandle,
}

impl Job {
    /// Make a job with no limit but one: its processes end when its last handle is closed. Breaking
    /// away from the job is not allowed, so a process cannot start one outside it.
    ///
    /// # Errors
    ///
    /// The error of the Windows call that failed.
    pub fn new() -> io::Result<Self> {
        Self::with_limits(&Limits::new())
    }

    /// Make a job like [`new`](Self::new) that also holds its processes to `limits`.
    ///
    /// # Errors
    ///
    /// The error of the Windows call that failed. A value Windows refuses (a rate of `0`, or over
    /// [`MAX_CPU_RATE`]) is `InvalidInput`.
    pub fn with_limits(limits: &Limits) -> io::Result<Self> {
        if limits.cpu_rate.is_some_and(|r| r == 0 || r > MAX_CPU_RATE)
            || limits.processes == Some(0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a CPU rate is 1 to 10000 and a process limit is at least 1",
            ));
        }
        // SAFETY: both arguments may be null: default security (the handle is not inheritable)
        // and no name (no other process can open the job).
        let raw = unsafe { CreateJobObjectW(null(), null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call returned a handle that this process owns; `OwnedHandle` closes it.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw as RawHandle) };

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Some(bytes) = limits.memory {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.JobMemoryLimit = usize::try_from(bytes).unwrap_or(usize::MAX);
        }
        if let Some(seconds) = limits.cpu_seconds {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_TIME;
            info.BasicLimitInformation.PerJobUserTimeLimit =
                i64::try_from(seconds.saturating_mul(TICKS_PER_SECOND)).unwrap_or(i64::MAX);
        }
        if let Some(n) = limits.processes {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            info.BasicLimitInformation.ActiveProcessLimit = n;
        }
        if limits.below_normal {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PRIORITY_CLASS;
            info.BasicLimitInformation.PriorityClass = BELOW_NORMAL_PRIORITY_CLASS;
        }
        // SAFETY: `info` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION for the whole call, and
        // the length is its size. The call copies it.
        let ok = unsafe {
            SetInformationJobObject(
                as_handle(&handle),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast::<c_void>(),
                size_of_u32::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if let Some(rate) = limits.cpu_rate {
            let mut control = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                    | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                ..JOBOBJECT_CPU_RATE_CONTROL_INFORMATION::default()
            };
            control.Anonymous.CpuRate = rate;
            // SAFETY: `control` is a valid JOBOBJECT_CPU_RATE_CONTROL_INFORMATION for the whole
            // call, and the length is its size. The call copies it.
            let ok = unsafe {
                SetInformationJobObject(
                    as_handle(&handle),
                    JobObjectCpuRateControlInformation,
                    std::ptr::from_ref(&control).cast::<c_void>(),
                    size_of_u32::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>(),
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self { handle })
    }

    /// What the job has used: its processes, its user CPU time and its peak memory.
    ///
    /// # Errors
    ///
    /// The error of the Windows call.
    pub fn accounting(&self) -> io::Result<Accounting> {
        let mut basic = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: `basic` is writable for the length given; the length out pointer may be null.
        let ok = unsafe {
            QueryInformationJobObject(
                as_handle(&self.handle),
                JobObjectBasicAccountingInformation,
                std::ptr::from_mut(&mut basic).cast::<c_void>(),
                size_of_u32::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>(),
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut extended = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: as above, for `extended`.
        let ok = unsafe {
            QueryInformationJobObject(
                as_handle(&self.handle),
                JobObjectExtendedLimitInformation,
                std::ptr::from_mut(&mut extended).cast::<c_void>(),
                size_of_u32::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>(),
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Accounting {
            active_processes: basic.ActiveProcesses,
            user_time: u64::try_from(basic.TotalUserTime).unwrap_or(0),
            peak_memory: u64::try_from(extended.PeakJobMemoryUsed).unwrap_or(u64::MAX),
        })
    }

    /// Start `command` in this job, with no moment in which it runs outside it.
    ///
    /// The process is created suspended, put in the job, and only then resumed, so nothing it
    /// starts can be outside the job. This sets the creation flags of `command` (no window, and
    /// suspended): do not set your own. Call it inside a Tokio runtime, like `Command::spawn`.
    ///
    /// # Errors
    ///
    /// The error of `spawn`, or of the Windows call that failed. In that case the process is
    /// killed: nothing runs outside the job.
    pub fn spawn(&self, command: &mut Command) -> io::Result<Child> {
        command.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
        let mut child = command.spawn()?;
        if let Err(e) = self.adopt(&child) {
            let _ = child.start_kill();
            return Err(e);
        }
        Ok(child)
    }

    /// End every process in the job now. A job with no process is not an error. A job that was
    /// terminated is for the end: make a new [`Job`] for the next command.
    ///
    /// # Errors
    ///
    /// The error of the Windows call.
    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: the handle is a job that this value owns, and is open for as long as `self` is.
        let ok = unsafe { TerminateJobObject(as_handle(&self.handle), KILLED) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// How many processes of the job are alive.
    ///
    /// # Errors
    ///
    /// The error of the Windows call.
    pub fn active_processes(&self) -> io::Result<u32> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: `info` is writable for the length given; the length out pointer may be null.
        let ok = unsafe {
            QueryInformationJobObject(
                as_handle(&self.handle),
                JobObjectBasicAccountingInformation,
                std::ptr::from_mut(&mut info).cast::<c_void>(),
                size_of_u32::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>(),
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.ActiveProcesses)
    }

    /// Put a suspended child in the job, then let it run.
    fn adopt(&self, child: &Child) -> io::Result<()> {
        let process = child
            .raw_handle()
            .ok_or_else(|| io::Error::other("the process has already ended"))?;
        let pid = child
            .id()
            .ok_or_else(|| io::Error::other("the process has already ended"))?;
        // SAFETY: both handles are open: the job is owned by `self`, and the process handle by
        // `child`, which the caller holds for the whole call.
        let ok = unsafe { AssignProcessToJobObject(as_handle(&self.handle), process as HANDLE) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        resume(pid)
    }
}

/// A handle of this process as the raw type the calls take.
fn as_handle(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle() as HANDLE
}

/// The size of `T` for a Windows call; a struct of these is far below `u32::MAX`.
fn size_of_u32<T>() -> u32 {
    u32::try_from(size_of::<T>()).unwrap_or(u32::MAX)
}

/// Resume the threads of a process that was created suspended. It has one: the main thread.
///
/// `CreateProcess` returns the thread handle, but `std` and Tokio close it, so the thread is found
/// by the id of its process. The process is suspended and held open by the caller, so its id is
/// not reused and no thread is added before the resume.
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: a snapshot of the threads of the system; the call has no pointer argument.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned a handle that this process owns; `OwnedHandle` closes it.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot as RawHandle) };

    let mut entry = THREADENTRY32 {
        dwSize: size_of_u32::<THREADENTRY32>(),
        ..THREADENTRY32::default()
    };
    let mut resumed = 0u32;
    // SAFETY: `entry` is writable and its `dwSize` is set, as the call requires.
    let mut more = unsafe { Thread32First(as_handle(&snapshot), &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            resume_thread(entry.th32ThreadID)?;
            resumed += 1;
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(as_handle(&snapshot), &mut entry) } != 0;
    }
    if resumed == 0 {
        return Err(io::Error::other("the process has no thread to resume"));
    }
    Ok(())
}

fn resume_thread(id: u32) -> io::Result<()> {
    // SAFETY: no pointer argument; the access asked for is the one `ResumeThread` needs.
    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, id) };
    if thread.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned a handle that this process owns; `OwnedHandle` closes it.
    let thread = unsafe { OwnedHandle::from_raw_handle(thread as RawHandle) };
    // SAFETY: the handle is open and has the access `ResumeThread` needs.
    if unsafe { ResumeThread(as_handle(&thread)) } == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        GetHandleInformation, HANDLE_FLAG_INHERIT, STATUS_QUOTA_EXCEEDED, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    use super::*;
    use windows_sys::Win32::System::JobObjects::IsProcessInJob;

    /// `cmd` runs `ping` as its own child: a tree of two processes, for about a minute.
    fn tree() -> Command {
        let mut command = Command::new("cmd.exe");
        command
            .args(["/c", "ping -n 60 127.0.0.1 >nul"])
            .kill_on_drop(true);
        command
    }

    /// The ids of the processes whose parent is `parent`.
    fn children_of(parent: u32) -> Vec<u32> {
        // SAFETY: a snapshot of the processes of the system; no pointer argument.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        assert_ne!(snapshot, INVALID_HANDLE_VALUE);
        // SAFETY: the snapshot is a handle this test owns; `OwnedHandle` closes it.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot as RawHandle) };
        // SAFETY: an all-zero PROCESSENTRY32W is a valid value of a plain C struct.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = size_of_u32::<PROCESSENTRY32W>();
        let mut found = Vec::new();
        // SAFETY: `entry` is writable and its `dwSize` is set.
        let mut more = unsafe { Process32FirstW(as_handle(&snapshot), &mut entry) } != 0;
        while more {
            if entry.th32ParentProcessID == parent {
                found.push(entry.th32ProcessID);
            }
            // SAFETY: as above.
            more = unsafe { Process32NextW(as_handle(&snapshot), &mut entry) } != 0;
        }
        found
    }

    /// Whether the process `pid` is in `job`. A process that is gone, or that this test may not
    /// open, is not.
    fn in_job(job: &Job, pid: u32) -> bool {
        // SAFETY: no pointer argument.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return false;
        }
        // SAFETY: the call returned a handle that this test owns; `OwnedHandle` closes it.
        let process = unsafe { OwnedHandle::from_raw_handle(process as RawHandle) };
        let mut result = 0;
        // SAFETY: both handles are open, and `result` is a valid out pointer.
        let ok =
            unsafe { IsProcessInJob(as_handle(&process), as_handle(&job.handle), &mut result) };
        ok != 0 && result != 0
    }

    /// Wait up to ten seconds for a grandchild of `child` that is in `job` to exist.
    ///
    /// A child of `child` is not always in the job: Windows may start `conhost.exe` for it, outside
    /// the job, and that process ends on its own time. Only a process in the job is a grandchild
    /// that the job must end.
    async fn grandchild(job: &Job, child: &Child) -> u32 {
        let pid = child.id().unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(found) = children_of(pid).into_iter().find(|p| in_job(job, *p)) {
                return found;
            }
            assert!(Instant::now() < until, "the child never started a process");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Whether the process `pid` has ended within ten seconds.
    fn ends(pid: u32) -> bool {
        // SAFETY: no pointer argument.
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if process.is_null() {
            // No such process any more: it has ended and its id is not held.
            return true;
        }
        // SAFETY: the call returned a handle that this test owns; `OwnedHandle` closes it.
        let process = unsafe { OwnedHandle::from_raw_handle(process as RawHandle) };
        // SAFETY: the handle is open and has the SYNCHRONIZE access.
        unsafe { WaitForSingleObject(as_handle(&process), 10_000) == WAIT_OBJECT_0 }
    }

    async fn ended(child: &mut Child) -> bool {
        tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .is_ok()
    }

    #[test]
    fn a_new_job_has_no_process() {
        let job = Job::new().unwrap();
        assert_eq!(job.active_processes().unwrap(), 0);
        job.terminate().unwrap();
    }

    #[test]
    fn the_job_handle_is_not_inheritable() {
        let job = Job::new().unwrap();
        let mut flags = 0u32;
        // SAFETY: the handle is open; `flags` is a valid out pointer.
        let ok = unsafe { GetHandleInformation(as_handle(&job.handle), &mut flags) };
        assert_ne!(ok, 0);
        assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
    }

    #[tokio::test]
    async fn a_command_runs_and_ends_in_the_job() {
        let job = Job::new().unwrap();
        let mut command = Command::new("cmd.exe");
        command.args(["/c", "exit 7"]);
        let mut child = job.spawn(&mut command).unwrap();
        let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .expect("a command that was resumed ends")
            .unwrap();
        assert_eq!(status.code(), Some(7));
    }

    #[tokio::test]
    async fn the_child_and_its_grandchild_are_in_the_job() {
        let job = Job::new().unwrap();
        let child = job.spawn(&mut tree()).unwrap();
        let _ = grandchild(&job, &child).await;
        assert!(job.active_processes().unwrap() >= 2);
        job.terminate().unwrap();
    }

    /// The timeout of a command: the caller gives up on it and ends the job.
    #[tokio::test]
    async fn a_timeout_that_ends_the_job_kills_the_tree() {
        let job = Job::new().unwrap();
        let mut child = job.spawn(&mut tree()).unwrap();
        let grandchild = grandchild(&job, &child).await;
        let waited = tokio::time::timeout(Duration::from_millis(300), child.wait()).await;
        assert!(waited.is_err(), "the command was to still run");

        job.terminate().unwrap();

        assert!(ended(&mut child).await, "the child is still alive");
        assert!(ends(grandchild), "the grandchild is still alive");
        assert_eq!(job.active_processes().unwrap(), 0);
    }

    #[tokio::test]
    async fn dropping_the_job_kills_the_tree() {
        let job = Job::new().unwrap();
        let mut child = job.spawn(&mut tree()).unwrap();
        let grandchild = grandchild(&job, &child).await;

        drop(job);

        assert!(ended(&mut child).await, "the child is still alive");
        assert!(ends(grandchild), "the grandchild is still alive");
    }

    #[test]
    fn a_limit_windows_refuses_is_invalid_input() {
        for limits in [
            Limits::new().with_cpu_rate(0),
            Limits::new().with_cpu_rate(MAX_CPU_RATE + 1),
            Limits::new().with_processes(0),
        ] {
            let e = Job::with_limits(&limits).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{limits:?}");
        }
    }

    #[test]
    fn every_limit_is_accepted_by_windows() {
        let limits = Limits::new()
            .with_memory(256 << 20)
            .with_cpu_rate(2500)
            .with_cpu_seconds(60)
            .with_processes(8)
            .below_normal();
        let job = Job::with_limits(&limits).unwrap();
        let used = job.accounting().unwrap();
        assert_eq!(used.active_processes, 0);
        assert_eq!(used.user_time, 0);
    }

    #[tokio::test]
    async fn a_job_past_its_user_time_limit_is_ended() {
        let job = Job::with_limits(&Limits::new().with_cpu_seconds(1)).unwrap();
        let mut command = Command::new("powershell.exe");
        command
            .args(["-NoProfile", "-Command", "while ($true) { }"])
            .kill_on_drop(true);
        let mut child = job.spawn(&mut command).unwrap();
        // Windows does not end a job when it passes its time: it "periodically checks" (the
        // interval is not documented). So there is no wall time to bound this wait with. It waits
        // for the process to end, and the exit status says that the job's time limit ended it. A
        // limit that is never enforced hangs until the CI job's own `timeout-minutes`.
        // The documentation names the Win32 code `ERROR_NOT_ENOUGH_QUOTA`; the process gets the
        // NTSTATUS `STATUS_QUOTA_EXCEEDED` (0xC0000044). Verified 2026-12-23, CI run 51220254015.
        let status = child.wait().await.unwrap();
        assert_eq!(
            status.code(),
            Some(STATUS_QUOTA_EXCEEDED),
            "the job's time limit did not end the spinner: {status:?}"
        );
        let used = job.accounting().unwrap();
        assert!(used.user_time >= TICKS_PER_SECOND, "{used:?}");
    }

    #[tokio::test]
    async fn a_job_at_its_process_limit_does_not_run_another_process() {
        let job = Job::with_limits(&Limits::new().with_processes(1)).unwrap();
        let mut command = Command::new("cmd.exe");
        command
            .args(["/c", "ping -n 2 127.0.0.1 >nul"])
            .kill_on_drop(true);
        let mut child = job.spawn(&mut command).unwrap();
        let status = tokio::time::timeout(Duration::from_secs(20), child.wait())
            .await
            .expect("the command ends")
            .unwrap();
        assert!(
            !status.success(),
            "the second process was to be refused: {status:?}"
        );
    }
}
