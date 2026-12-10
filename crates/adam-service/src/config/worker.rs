//! [`WorkerSettings`]: the settings of the roles that run workers.

use super::*;

/// The default of `MAX_PARALLEL_TOOL_CALLS`.
pub const DEFAULT_MAX_PARALLEL_TOOL_CALLS: usize = 10;

/// The most `MAX_PARALLEL_TOOL_CALLS` may say.
pub const MAX_PARALLEL_TOOL_CALLS_LIMIT: usize = 32;

/// `MAX_PARALLEL_TOOL_CALLS`: 1 to [`MAX_PARALLEL_TOOL_CALLS_LIMIT`], the default when unset or blank;
/// anything else is a problem and the default.
pub(super) fn parse_max_parallel(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> usize {
    const NAME: &str = "MAX_PARALLEL_TOOL_CALLS";
    let n = parse_or(get, NAME, DEFAULT_MAX_PARALLEL_TOOL_CALLS, problems);
    if (1..=MAX_PARALLEL_TOOL_CALLS_LIMIT).contains(&n) {
        return n;
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MAX_PARALLEL_TOOL_CALLS_LIMIT}, got {n}"
    ));
    DEFAULT_MAX_PARALLEL_TOOL_CALLS
}

/// The default of `MAX_TOOL_CALLS_IN_FLIGHT`: the desktop's four (ADR 0065 decision 11).
pub const DEFAULT_MAX_TOOL_CALLS_IN_FLIGHT: usize = 4;

/// The most `MAX_TOOL_CALLS_IN_FLIGHT` may say.
pub const MAX_TOOL_CALLS_IN_FLIGHT_LIMIT: usize = 256;

/// The default of `MAX_MODEL_CALLS`: the desktop's two.
pub const DEFAULT_MAX_MODEL_CALLS: usize = 2;

/// The most `MAX_MODEL_CALLS` may say.
pub const MAX_MODEL_CALLS_LIMIT: usize = 64;

/// The default of `MAX_PROCESSES`: the desktop's four (ADR 0065 decision 11).
pub const DEFAULT_MAX_PROCESSES: usize = 4;

/// The most `MAX_PROCESSES` may say.
pub const MAX_PROCESSES_LIMIT: usize = 256;

/// The default of `MAX_GIT_PROCESSES`.
pub const DEFAULT_MAX_GIT_PROCESSES: usize = 2;

/// The most `MAX_GIT_PROCESSES` may say.
pub const MAX_GIT_PROCESSES_LIMIT: usize = 64;

/// The least `COMMAND_MEMORY_MAX` may say: 64 MiB, under which no shell starts.
pub const COMMAND_MEMORY_MIN: u64 = 64 * 1024 * 1024;

/// The least `COMMAND_CPU_MAX` may say, in millicores: a tenth of a core.
pub const COMMAND_CPU_MIN: u32 = 100;

/// The most `MODEL_TOKENS_PER_MINUTE` may say.
pub const MODEL_TOKENS_PER_MINUTE_LIMIT: u32 = 100_000_000;

/// A count variable in `low..=high`, the default when unset or blank, a problem and the default
/// when it is not.
pub(super) fn bounded_count(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: usize,
    high: usize,
    problems: &mut Vec<String>,
) -> usize {
    let n = parse_or(get, name, default, problems);
    if (1..=high).contains(&n) {
        return n;
    }
    problems.push(format!("{name} must be between 1 and {high}, got {n}"));
    default
}

/// `MODEL_TOKENS_PER_MINUTE`: unset or blank meters no tokens; otherwise 1 to
/// [`MODEL_TOKENS_PER_MINUTE_LIMIT`], and anything else is a problem and no rate.
pub(super) fn parse_tokens_per_minute(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<u32> {
    const NAME: &str = "MODEL_TOKENS_PER_MINUTE";
    let raw = get(NAME)?;
    let Ok(n) = raw.trim().parse::<u32>() else {
        problems.push(format!("{NAME} is invalid ({raw:?}): not a whole number"));
        return None;
    };
    if (1..=MODEL_TOKENS_PER_MINUTE_LIMIT).contains(&n) {
        return Some(n);
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MODEL_TOKENS_PER_MINUTE_LIMIT}, got {n}"
    ));
    None
}

/// The RAM of this machine, in bytes, where the system says (`MemTotal` of `/proc/meminfo`).
pub(super) fn total_ram() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    kib.checked_mul(1024)
}

/// `COMMAND_MEMORY_MAX`: a size (`2GB`, `512MiB`, bytes) of at least [`COMMAND_MEMORY_MIN`]; unset or
/// blank is a quarter of the RAM, at most 8 GB. Anything else is a problem and the default.
pub(super) fn parse_command_memory(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> u64 {
    const NAME: &str = "COMMAND_MEMORY_MAX";
    let default = adam_budget::default_command_memory(total_ram());
    let Some(raw) = get(NAME) else {
        return default;
    };
    match adam_budget::parse_bytes(&raw) {
        Ok(bytes) if bytes >= COMMAND_MEMORY_MIN => bytes,
        Ok(bytes) => {
            problems.push(format!(
                "{NAME} must be at least {COMMAND_MEMORY_MIN} bytes (64 MiB), got {bytes}"
            ));
            default
        }
        Err(e) => {
            problems.push(format!("{NAME} is invalid ({raw:?}): {e}"));
            default
        }
    }
}

/// `COMMAND_CPU_MAX`: cores (`2`, `1.5`) or millicores (`500m`) of at least [`COMMAND_CPU_MIN`];
/// unset or blank is half the cores, at least one. Anything else is a problem and the default.
pub(super) fn parse_command_cpu(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> u32 {
    const NAME: &str = "COMMAND_CPU_MAX";
    let cores =
        std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(1));
    let default = adam_budget::default_command_cpu(cores);
    let Some(raw) = get(NAME) else {
        return default;
    };
    match adam_budget::parse_millicores(&raw) {
        Ok(milli) if milli >= COMMAND_CPU_MIN => milli,
        Ok(milli) => {
            problems.push(format!(
                "{NAME} must be at least {COMMAND_CPU_MIN} millicores (0.1 core), got {milli}"
            ));
            default
        }
        Err(e) => {
            problems.push(format!("{NAME} is invalid ({raw:?}): {e}"));
            default
        }
    }
}

/// `MAX_RUN_CONTINUATIONS`: the most times `run.ending` hooks may keep one run going (ADR 0050,
/// decision 10), 0 to this.
pub const MAX_RUN_CONTINUATIONS_LIMIT: u32 = 20;
/// The default of `MAX_RUN_CONTINUATIONS`.
pub const DEFAULT_MAX_RUN_CONTINUATIONS: u32 = 3;

/// `WORKERS`, `WORKER_ID` and `MAX_PARALLEL_TOOL_CALLS`: how a worker process takes runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSettings {
    /// `WORKERS`: runs advanced concurrently.
    pub workers: usize,
    /// `WORKER_ID`: the lease identity of this worker. `None`: a random one per process.
    pub worker_id: Option<String>,
    /// `MAX_PARALLEL_TOOL_CALLS`: the most tool calls of one model turn that run at the same time,
    /// 1 to [`MAX_PARALLEL_TOOL_CALLS_LIMIT`] (`1` is one at a time). An agent file's
    /// `limits.max_parallel` may lower it for that agent, never raise it.
    pub max_parallel_tool_calls: usize,
    /// `MAX_TOOL_CALLS_IN_FLIGHT`: the most tool calls of the whole process that run at once, 1 to
    /// [`MAX_TOOL_CALLS_IN_FLIGHT_LIMIT`]. The per-turn bound sits inside it (ADR 0065).
    pub max_tool_calls_in_flight: usize,
    /// `MAX_MODEL_CALLS`: the most model calls in flight in the process, 1 to
    /// [`MAX_MODEL_CALLS_LIMIT`].
    pub max_model_calls: usize,
    /// `MODEL_TOKENS_PER_MINUTE`: the model's tokens per minute, or `None` to meter none.
    pub model_tokens_per_minute: Option<u32>,
    /// `MAX_PROCESSES`: the most commands (`run`, `run_command`, checks, background commands and
    /// language servers) at once, 1 to [`MAX_PROCESSES_LIMIT`] (ADR 0065).
    pub max_processes: usize,
    /// `MAX_GIT_PROCESSES`: the most git processes at once, 1 to [`MAX_GIT_PROCESSES_LIMIT`].
    pub max_git_processes: usize,
    /// `COMMAND_MEMORY_MAX`: the memory one command may use, in bytes.
    pub command_memory_max: u64,
    /// `COMMAND_CPU_MAX`: the CPU one command may use, in millicores.
    pub command_cpu_max: u32,
    /// `MAX_RUN_CONTINUATIONS`: the most times `run.ending` hooks may keep one run going, 0 to
    /// `MAX_RUN_CONTINUATIONS_LIMIT`; hand it to `LlmAgentBuilder::max_run_continuations`.
    pub max_run_continuations: u32,
}

impl WorkerSettings {
    /// Read `WORKERS` (at least 1) and `WORKER_ID` (see [`is_worker_id`]), adding a problem for
    /// each one that is unusable.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let workers = parse_or(&get, "WORKERS", 4usize, problems);
        if workers == 0 {
            problems.push("WORKERS must be at least 1".into());
        }
        let worker_id = get("WORKER_ID").map(|id| id.trim().to_owned());
        if let Some(id) = &worker_id
            && !is_worker_id(id)
        {
            problems.push(format!(
                "WORKER_ID {id:?} is not usable: 1 to 128 letters, digits, `.`, `_` or `-`, not starting with `.`"
            ));
        }
        let max_parallel_tool_calls = parse_max_parallel(&get, problems);
        let max_tool_calls_in_flight = bounded_count(
            &get,
            "MAX_TOOL_CALLS_IN_FLIGHT",
            DEFAULT_MAX_TOOL_CALLS_IN_FLIGHT,
            MAX_TOOL_CALLS_IN_FLIGHT_LIMIT,
            problems,
        );
        let max_model_calls = bounded_count(
            &get,
            "MAX_MODEL_CALLS",
            DEFAULT_MAX_MODEL_CALLS,
            MAX_MODEL_CALLS_LIMIT,
            problems,
        );
        let model_tokens_per_minute = parse_tokens_per_minute(&get, problems);
        let max_processes = bounded_count(
            &get,
            "MAX_PROCESSES",
            DEFAULT_MAX_PROCESSES,
            MAX_PROCESSES_LIMIT,
            problems,
        );
        let max_git_processes = bounded_count(
            &get,
            "MAX_GIT_PROCESSES",
            DEFAULT_MAX_GIT_PROCESSES,
            MAX_GIT_PROCESSES_LIMIT,
            problems,
        );
        let command_memory_max = parse_command_memory(&get, problems);
        let command_cpu_max = parse_command_cpu(&get, problems);
        let max_run_continuations = {
            let n = parse_or(
                &get,
                "MAX_RUN_CONTINUATIONS",
                DEFAULT_MAX_RUN_CONTINUATIONS,
                problems,
            );
            if n > MAX_RUN_CONTINUATIONS_LIMIT {
                problems.push(format!(
                    "MAX_RUN_CONTINUATIONS must be between 0 and {MAX_RUN_CONTINUATIONS_LIMIT}, got {n}"
                ));
                DEFAULT_MAX_RUN_CONTINUATIONS
            } else {
                n
            }
        };
        Self {
            workers,
            worker_id,
            max_parallel_tool_calls,
            max_tool_calls_in_flight,
            max_model_calls,
            model_tokens_per_minute,
            max_processes,
            max_git_processes,
            command_memory_max,
            command_cpu_max,
            max_run_continuations,
        }
    }

    /// The process's budget: this many runs ([`WORKERS`](Self::workers)), the two pools of
    /// [ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md)
    /// slice 2, the process pools and the memory and CPU of one command (slice 3) and, when the
    /// deployment meters them, the tokens per minute. Every other ceiling is `Budget::UNLIMITED`:
    /// the slices that build them lower it.
    #[must_use]
    pub fn budget(&self) -> adam_budget::Budget {
        let budget = adam_budget::Budget::builder()
            .runs(u32::try_from(self.workers).unwrap_or(u32::MAX))
            .tool_calls(u32::try_from(self.max_tool_calls_in_flight).unwrap_or(u32::MAX))
            .model_calls(u32::try_from(self.max_model_calls).unwrap_or(u32::MAX))
            .processes(u32::try_from(self.max_processes).unwrap_or(u32::MAX))
            .git(u32::try_from(self.max_git_processes).unwrap_or(u32::MAX))
            .command_memory(self.command_memory_max)
            .command_cpu(self.command_cpu_max)
            // The share ADR 0065 decision 11 gives one conversation: half of each pool.
            .per_conversation_share(adam_budget::Ratio::HALF);
        match self.model_tokens_per_minute {
            Some(tokens) => budget.tokens_per_minute(tokens).build(),
            None => budget.build(),
        }
    }

    /// The runtime options these settings give: this many runs at once, under this id. The claim
    /// scope is any run's, as for a worker that keeps no files of a run; a binary that pins runs
    /// sets [`RuntimeOptions::claim_scope`] itself.
    pub fn options(&self) -> RuntimeOptions {
        RuntimeOptions {
            worker_id: self.worker_id.clone(),
            concurrency: self.workers,
            ..RuntimeOptions::default()
        }
    }
}
