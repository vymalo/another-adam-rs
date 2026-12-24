//! A load test of the PostgreSQL store: many runs of a real [`LlmAgent`] over a scripted model, ramped in steps, to
//! see which part of the store gives way first. How to run it and how to read it: `docs/how-to/testing/store-load.md`.
//!
//! It is a **measurement, not a gate**: no CI job runs it, and it asserts nothing about speed. It writes to its own
//! tables (`load_`) of the database it is given and leaves them there. Use a throwaway server, never a shared one.
//!
//! One process plays `REPLICAS` replicas: each has a runtime, a pool and a notification listener of its own, as a
//! deployed process has. `STEPS` is how many people talk to the agent at once: each starts a run, waits for its end
//! and starts the next, so the number of open runs is constant within a step.
#![allow(clippy::unwrap_used, clippy::expect_used)] // a measurement asserts by unwrapping

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use adam_cell::Cell;
use adam_core::{DynStore, RunId, RunStatus, Store};
use adam_llm_agent::{Limits, LlmAgent, Tool, ToolCtx, ToolError, ToolOutput, user_message};
use adam_model::{
    ContentPart, DynModel, FinishReason, Message, ModelClient, ModelDelta, ModelError,
    ModelRequest, ModelResponse, ToolCall, ToolSpec, Usage,
};
use adam_notify_postgres::PgNotify;
use adam_postgres::{PgConfig, PoolSettings};
use adam_runtime::{BroadcastSink, DynEventSink, EventSink, RunEvent, Runtime};
use adam_store_postgres::PgStore;
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::{self, BoxStream};
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};

const AGENT: &str = "load";
const TABLES: &str = "load_";
/// How often the streaming model says a few words. The agent cuts them into pieces of its own.
const WORDS_EVERY: Duration = Duration::from_millis(50);
/// What it says each time: about 40 tokens a second.
const WORDS: &str = "a few more ";
/// How often the server is asked what its sessions wait for.
const SAMPLE_EVERY: Duration = Duration::from_millis(200);

/// The variable `name`, or `default` when it is unset or empty. A value that does not parse stops the test.
fn setting<T: FromStr>(name: &str, default: T) -> T {
    match std::env::var(name) {
        Ok(raw) if !raw.trim().is_empty() => raw
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("{name}={raw} is not a value it takes")),
        _ => default,
    }
}

#[derive(Debug, Clone)]
struct Config {
    url: String,
    steps: Vec<usize>,
    replicas: usize,
    workers: usize,
    pool: u32,
    turns: usize,
    think: Duration,
    tool_bytes: usize,
    warmup: Duration,
    hold: Duration,
    stream: bool,
    local_events: bool,
    notifier: bool,
    watch: bool,
    pg_cpu: Option<String>,
}

impl Config {
    fn from_env() -> Self {
        let steps: String = setting("STEPS", "16,64,256".to_owned());
        Self {
            url: std::env::var("ADAM_LOAD_POSTGRES_URL")
                .expect("ADAM_LOAD_POSTGRES_URL names a throwaway PostgreSQL 18"),
            steps: steps
                .split(',')
                .map(|n| n.trim().parse().expect("STEPS is a list of numbers"))
                .collect(),
            replicas: setting("REPLICAS", 2),
            workers: setting("WORKERS", 4),
            pool: setting("POOL", adam_postgres::DEFAULT_POOL_SIZE),
            turns: setting("TURNS", 5).max(1),
            think: Duration::from_millis(setting("THINK_MS", 2_000)),
            tool_bytes: setting("TOOL_BYTES", 4_096),
            warmup: Duration::from_secs(setting("WARMUP_SECS", 5)),
            hold: Duration::from_secs(setting("HOLD_SECS", 15)),
            stream: setting("STREAM", true),
            local_events: setting("LOCAL_EVENTS", false),
            notifier: setting("NOTIFIER", true),
            watch: setting("WATCH", true),
            pg_cpu: std::env::var("PG_CPUACCT").ok(),
        }
    }
}

// ---- the agent: a scripted model that takes its time, and a tool that answers a fixed size ----------------------

/// Asks for the tool until its last turn, then answers. It reads the turn from the request, so any replica can take
/// the next step of a run.
struct ScriptedModel {
    turns: usize,
    think: Duration,
    stream: bool,
    /// Model calls in flight, over every replica: the runs that are being worked on.
    thinking: Arc<AtomicUsize>,
    answered: Arc<AtomicU64>,
}

/// The turn of the run this request is: how many answers the history holds.
fn turn_of(req: &ModelRequest) -> usize {
    req.messages
        .iter()
        .filter(|m| matches!(m, Message::Assistant { .. }))
        .count()
}

/// How long the model takes for `turn` of `run`: half to one and a half times `think`, each turn on its own, so runs
/// that were claimed together do not come back together. It depends on nothing but its arguments, so the report knows
/// the model time of a run.
fn think_time(run: &str, turn: usize, think: Duration) -> Duration {
    let mut hasher = DefaultHasher::new();
    (run, turn).hash(&mut hasher);
    think.mul_f64(0.5 + (hasher.finish() % 1_000) as f64 / 1_000.0)
}

impl ScriptedModel {
    fn think_time(&self, req: &ModelRequest) -> Duration {
        // The person's message is the run's id.
        let run = req
            .messages
            .iter()
            .find(|m| matches!(m, Message::User { .. }))
            .map(Message::text)
            .unwrap_or_default();
        think_time(&run, turn_of(req), self.think)
    }

    fn answer(&self, req: &ModelRequest, think: Duration) -> ModelResponse {
        let turn = turn_of(req);
        let last = turn + 1 >= self.turns;
        let words = if self.stream {
            WORDS.repeat((think.as_millis() / WORDS_EVERY.as_millis()).max(1) as usize)
        } else {
            WORDS.to_owned()
        };
        // A different call each turn: the agent refuses one that repeats itself.
        let calls = if last {
            Vec::new()
        } else {
            vec![ToolCall::new(
                format!("call-{turn}"),
                "look",
                json!({ "at": turn }),
            )]
        };
        ModelResponse {
            message: Message::Assistant {
                extra_content: None,
                content: vec![ContentPart::Text { text: words }],
                tool_calls: calls,
                reasoning: None,
                provider: None,
            },
            finish: if last {
                FinishReason::Stop
            } else {
                FinishReason::ToolCalls
            },
            usage: Usage::new(1_000, 80),
            reasoning: None,
        }
    }
}

/// Counts a model call as in flight until it is dropped, however the call ends.
struct Thinking(Arc<AtomicUsize>);

impl Thinking {
    fn start(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Relaxed);
        Self(count.clone())
    }
}

impl Drop for Thinking {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        let _thinking = Thinking::start(&self.thinking);
        let think = self.think_time(&req);
        tokio::time::sleep(think).await;
        self.answered.fetch_add(1, Relaxed);
        Ok(self.answer(&req, think))
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let think = self.think_time(&req);
        let response = self.answer(&req, think);
        let pieces = (think.as_millis() / WORDS_EVERY.as_millis()).max(1) as u32;
        // Each piece at its own moment, so the timer's rounding does not add up over a call.
        let (from, every) = (tokio::time::Instant::now(), think / pieces);
        let answered = self.answered.clone();
        let thinking = Thinking::start(&self.thinking);
        let words = stream::iter(0..pieces).then(move |n| async move {
            tokio::time::sleep_until(from + every * (n + 1)).await;
            Ok(ModelDelta::Text(WORDS.to_owned()))
        });
        let end = stream::once(async move {
            drop(thinking);
            answered.fetch_add(1, Relaxed);
            Ok(ModelDelta::Finished(response))
        });
        Ok(words.chain(end).boxed())
    }
}

/// `bytes` of text that does not repeat itself, so the server cannot store it in less room than a real answer takes.
fn filler(bytes: usize) -> String {
    let mut text = String::with_capacity(bytes + 17);
    let mut n = 0_u64;
    while text.len() < bytes {
        let mut hasher = DefaultHasher::new();
        n.hash(&mut hasher);
        text.push_str(&format!("{:016x} ", hasher.finish()));
        n += 1;
    }
    text.truncate(bytes);
    text
}

struct Look {
    answer: String,
    looked: Arc<AtomicU64>,
}

#[async_trait]
impl Tool for Look {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "look".into(),
            description: "Answers a text of a fixed size".into(),
            parameters: json!({"type": "object", "properties": {"at": {"type": "integer"}}}),
        }
    }

    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.looked.fetch_add(1, Relaxed);
        Ok(ToolOutput::text(self.answer.clone()))
    }
}

// ---- what is measured in this process ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Window {
    /// What each run that ended took beyond its model calls, per model call.
    added: Vec<Duration>,
    /// How long each run waited for a worker to claim it the first time.
    claimed: Vec<Duration>,
    failed: u64,
    refused: u64,
    first_error: Option<String>,
}

struct Waiter {
    started: Instant,
    claimed: bool,
    done: Option<oneshot::Sender<bool>>,
}

/// Hears each runtime's own status events, which it emits after the commit, so waiting for a run costs the store
/// nothing.
#[derive(Default)]
struct Heard {
    waiting: Cell<HashMap<RunId, Waiter>>,
    window: Cell<Window>,
}

struct Listening {
    inner: DynEventSink,
    heard: Arc<Heard>,
}

#[async_trait]
impl EventSink for Listening {
    async fn emit(&self, run: RunId, agent: &str, event: RunEvent) {
        if let RunEvent::Status { status, detail } = &event {
            if *status == RunStatus::Failed {
                let why = detail.clone().unwrap_or_default();
                self.heard
                    .window
                    .with(|w| w.first_error = w.first_error.take().or(Some(why)));
            }
            let (first_claim, done) = self.heard.waiting.with(|waiting| {
                let Some(waiter) = waiting.get_mut(&run) else {
                    return (None, None);
                };
                let first = (!std::mem::replace(&mut waiter.claimed, true))
                    .then(|| waiter.started.elapsed());
                let done = status.is_terminal().then(|| waiter.done.take()).flatten();
                (first, done)
            });
            if let Some(after) = first_claim {
                self.heard.window.with(|w| w.claimed.push(after));
            }
            if let Some(done) = done {
                let _ = done.send(*status == RunStatus::Done);
            }
        }
        self.inner.emit(run, agent, event).await;
    }
}

struct Replica {
    runtime: Runtime,
    store: PgStore,
    notify: PgNotify,
}

fn agent(config: &Config, model: DynModel, looked: Arc<AtomicU64>) -> LlmAgent {
    LlmAgent::builder(AGENT, model, "scripted")
        .instructions("You are the agent of a load test.")
        .tool(Look {
            answer: filler(config.tool_bytes),
            looked,
        })
        .stream_text(config.stream)
        .limits(Limits {
            max_turns: u32::MAX,
            max_tool_calls: u32::MAX,
            ..Limits::default()
        })
        .build()
}

async fn replica(
    config: &Config,
    n: usize,
    model: DynModel,
    heard: Arc<Heard>,
) -> Result<Replica, adam_core::StoreError> {
    let pg = PgConfig::parse(&config.url)?;
    let store = PgStore::from_settings(pg.clone(), None, &PoolSettings::with_max(config.pool))?
        .with_table_prefix(TABLES)?;
    if n == 0 {
        store.migrate().await?;
    }
    let notify = PgNotify::new(store.pool().clone(), pg, BroadcastSink::default())
        .local_only(config.local_events);
    let agent = agent(config, model, Arc::default());
    let shared: DynStore = Arc::new(store.clone());
    let mut builder = Runtime::builder(shared)
        .agent(agent)
        .worker_id(format!("load-{n}"))
        .concurrency(config.workers)
        .event_sink(Listening {
            inner: Arc::new(notify.event_sink()),
            heard,
        });
    if config.notifier {
        builder = builder.notifier(notify.notifier());
    }
    Ok(Replica {
        runtime: builder.build(),
        store,
        notify,
    })
}

/// One person: starts a run, waits for its end, starts the next. A watcher reads the run every 2 s, as the A2A server
/// does for a client that holds the stream open.
async fn person(
    config: Arc<Config>,
    runtime: Runtime,
    heard: Arc<Heard>,
    stop: watch::Receiver<bool>,
) {
    // Not all at the same moment: the runs of a step are spread over one model call.
    let spread = config
        .think
        .mul_f64(f64::from(RunId::new().0.as_fields().0 % 1_000) / 1_000.0);
    tokio::time::sleep(spread).await;
    while !*stop.borrow() {
        let run = RunId::new();
        let (done, ended) = oneshot::channel();
        let started = Instant::now();
        heard.waiting.with(|w| {
            w.insert(
                run,
                Waiter {
                    started,
                    claimed: false,
                    done: Some(done),
                },
            )
        });
        let conversation = run.to_string();
        let begun = runtime
            .start_with_id(run, AGENT, user_message(&conversation), Some(&conversation))
            .await;
        if let Err(e) = begun {
            heard.waiting.with(|w| w.remove(&run));
            heard.window.with(|w| {
                w.refused += 1;
                w.first_error.get_or_insert_with(|| e.to_string());
            });
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        let watcher = config.watch.then(|| {
            let runtime = runtime.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let _ = runtime.view(run).await;
                }
            })
        });
        let ok = ended.await.unwrap_or(false);
        if let Some(watcher) = watcher {
            watcher.abort();
        }
        heard.waiting.with(|w| w.remove(&run));
        heard.window.with(|w| {
            if ok {
                w.added.push(added_per_turn(
                    &conversation,
                    started.elapsed(),
                    config.turns,
                    config.think,
                ));
            } else {
                w.failed += 1;
            }
        });
    }
}

// ---- what is measured in the server -----------------------------------------------------------------------------

/// The counters of the server and of both processes' CPU, read at the two ends of a window.
#[derive(Debug, Clone, Copy, Default)]
struct Counters {
    commits: i64,
    wal_bytes: i64,
    pg_cpu: Option<Duration>,
    own_cpu: Option<Duration>,
    answered: u64,
}

fn own_cpu() -> Option<Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The fields after the command's closing parenthesis; user and system time are the 12th and 13th, in ticks of
    // 10 ms (`USER_HZ` is 100 on Linux).
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let ticks = fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?;
    Some(Duration::from_millis(ticks * 10))
}

async fn counters(config: &Config, admin: &PgStore, answered: &AtomicU64) -> Counters {
    let row = admin
        .pool()
        .get()
        .await
        .expect("a connection for the counters")
        .query_one(
            "SELECT (SELECT xact_commit FROM pg_stat_database WHERE datname = current_database()),
                    (SELECT wal_bytes::int8 FROM pg_stat_wal)",
            &[],
        )
        .await
        .expect("the server's counters");
    Counters {
        commits: row.get(0),
        wal_bytes: row.get(1),
        pg_cpu: config.pg_cpu.as_ref().and_then(|path| {
            let nanos = std::fs::read_to_string(path).ok()?;
            Some(Duration::from_nanos(nanos.trim().parse().ok()?))
        }),
        own_cpu: own_cpu(),
        answered: answered.load(Relaxed),
    }
}

#[derive(Debug, Default)]
struct Samples {
    count: u32,
    /// Sessions in a statement, by what they wait for (`on CPU` when for nothing).
    sessions: BTreeMap<String, u64>,
    /// Calls that wait for a connection, summed over the replicas.
    pool_waiting: Vec<usize>,
    /// Connections the pools have handed out, summed over the replicas.
    pool_in_use: Vec<usize>,
    thinking: Vec<usize>,
}

async fn sample(
    admin: PgStore,
    replicas: Arc<Vec<Replica>>,
    thinking: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
) -> Samples {
    let mut samples = Samples::default();
    while !stop.load(Relaxed) {
        tokio::time::sleep(SAMPLE_EVERY).await;
        samples.count += 1;
        samples.thinking.push(thinking.load(Relaxed));
        let pools = replicas.iter().map(|r| r.store.pool().status());
        let (waiting, in_use) = pools.fold((0, 0), |(waiting, in_use), pool| {
            (
                waiting + pool.waiting,
                in_use + pool.size.saturating_sub(pool.available),
            )
        });
        samples.pool_waiting.push(waiting);
        samples.pool_in_use.push(in_use);
        let Ok(client) = admin.pool().get().await else {
            continue;
        };
        let rows = client
            .query(
                "SELECT coalesce(wait_event_type || ':' || wait_event, 'on CPU'), count(*)
                   FROM pg_stat_activity
                  WHERE state = 'active' AND backend_type = 'client backend' AND pid <> pg_backend_pid()
                    AND datname = current_database()
                  GROUP BY 1",
                &[],
            )
            .await
            .unwrap_or_default();
        for row in rows {
            *samples.sessions.entry(row.get(0)).or_default() +=
                u64::try_from(row.get::<_, i64>(1)).unwrap_or(0);
        }
    }
    samples
}

struct Statement {
    name: String,
    calls: i64,
    total_ms: f64,
    mean_ms: f64,
}

/// The statements the server ran, the most frequent first. Empty without `pg_stat_statements`. Their time leaves out
/// the commit, so the wait for the WAL shows in the sessions, not here.
async fn statements(admin: &PgStore) -> Vec<Statement> {
    let Ok(client) = admin.pool().get().await else {
        return Vec::new();
    };
    client
        .query(
            // Every store call is one function; anything else is named by its first words.
            "SELECT coalesce(substring(query from '(load_[a-z_]+)\\('), substring(query from 'pg_notify'),
                             left(regexp_replace(query, '\\s+', ' ', 'g'), 40)),
                    sum(calls)::int8, sum(total_exec_time)::float8,
                    (sum(total_exec_time) / sum(calls))::float8
               FROM pg_stat_statements
              WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
                AND query NOT LIKE '%pg_stat_%'
              GROUP BY 1 ORDER BY 2 DESC LIMIT 12",
            &[],
        )
        .await
        .map(|rows| {
            rows.iter()
                .map(|row| Statement {
                    name: row.get(0),
                    calls: row.get(1),
                    total_ms: row.get(2),
                    mean_ms: row.get(3),
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---- the report -------------------------------------------------------------------------------------------------

/// The value at `percent` of `values` (nearest rank), or zero when there is none.
fn percentile<T: Copy + Ord + Default>(values: &[T], percent: usize) -> T {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (sorted.len() * percent).div_ceil(100).max(1) - 1;
    sorted.get(rank).copied().unwrap_or_default()
}

/// What `run` took beyond its model calls, per model call: the runtime's and the store's part, and the time it waited
/// for a worker.
fn added_per_turn(run: &str, took: Duration, turns: usize, think: Duration) -> Duration {
    let model: Duration = (0..turns).map(|turn| think_time(run, turn, think)).sum();
    took.saturating_sub(model) / u32::try_from(turns.max(1)).unwrap_or(u32::MAX)
}

/// The duration at `percent` in milliseconds, or `n/a` when no run got that far in the window.
fn ms(values: &[Duration], percent: usize) -> String {
    if values.is_empty() {
        return "n/a".into();
    }
    format!("{:.0}", percentile(values, percent).as_secs_f64() * 1e3)
}

fn cores(before: Option<Duration>, after: Option<Duration>, over: Duration) -> String {
    match (before, after) {
        (Some(before), Some(after)) => format!(
            "{:.2}",
            after.saturating_sub(before).as_secs_f64() / over.as_secs_f64()
        ),
        _ => "n/a".into(),
    }
}

#[tokio::main]
async fn main() {
    let config = Arc::new(Config::from_env());
    let heard = Arc::new(Heard::default());
    let thinking = Arc::new(AtomicUsize::new(0));
    let answered = Arc::new(AtomicU64::new(0));
    let model: DynModel = Arc::new(ScriptedModel {
        turns: config.turns,
        think: config.think,
        stream: config.stream,
        thinking: thinking.clone(),
        answered: answered.clone(),
    });
    let admin = PgStore::connect_with_pool_size(&config.url, 2)
        .await
        .expect("connect to the throwaway server");
    let counting = match admin.pool().get().await {
        Ok(client) => client
            .batch_execute("CREATE EXTENSION IF NOT EXISTS pg_stat_statements; SELECT pg_stat_statements_reset()")
            .await
            .is_ok(),
        Err(_) => false,
    };
    let mut replicas = Vec::with_capacity(config.replicas);
    for n in 0..config.replicas {
        replicas.push(
            replica(&config, n, model.clone(), heard.clone())
                .await
                .expect("a replica"),
        );
    }
    let replicas = Arc::new(replicas);
    let (stop, stopped) = watch::channel(false);
    let mut processes = Vec::new();
    for replica in replicas.iter() {
        let (runtime, mut end) = (replica.runtime.clone(), stopped.clone());
        processes.push(tokio::spawn(async move {
            let _ = runtime
                .run_worker(async move { drop(end.wait_for(|end| *end).await) })
                .await;
        }));
        let (notify, mut end) = (replica.notify.clone(), stopped.clone());
        processes.push(tokio::spawn(async move {
            let _ = notify
                .run(async move { drop(end.wait_for(|end| *end).await) })
                .await;
        }));
    }

    println!(
        "{} replicas, {} workers each, pool of {} each; {} model calls of {} ms per run, tool answers of {} bytes; \
         stream {}, events across processes {}, notifier {}, watcher {}",
        config.replicas,
        config.workers,
        config.pool,
        config.turns,
        config.think.as_millis(),
        config.tool_bytes,
        config.stream,
        !config.local_events,
        config.notifier,
        config.watch
    );
    println!();
    println!(
        "| runs open | in a model call | model calls/s | of ideal | first claim p95 ms | added per call p50 ms | p95 ms | failed | refused | commits/s | WAL MB/s | server cores | own cores | connections in use p50 | pool waiters p50 | p95 |"
    );
    println!("|{}", "---:|".repeat(16));

    let mut people = Vec::new();
    let mut details = String::new();
    for &target in &config.steps {
        for n in people.len()..target {
            let runtime = replicas[n % replicas.len()].runtime.clone();
            people.push(tokio::spawn(person(
                config.clone(),
                runtime,
                heard.clone(),
                stopped.clone(),
            )));
        }
        tokio::time::sleep(config.think + config.warmup).await;

        if counting && let Ok(client) = admin.pool().get().await {
            let _ = client
                .batch_execute("SELECT pg_stat_statements_reset()")
                .await;
        }
        heard.window.with(std::mem::take);
        let enough = Arc::new(AtomicBool::new(false));
        let sampler = tokio::spawn(sample(
            admin.clone(),
            replicas.clone(),
            thinking.clone(),
            enough.clone(),
        ));
        let before = counters(&config, &admin, &answered).await;
        let from = Instant::now();
        tokio::time::sleep(config.hold).await;
        let after = counters(&config, &admin, &answered).await;
        let over = from.elapsed();
        enough.store(true, Relaxed);
        let samples = sampler.await.expect("the sampler");
        let window = heard.window.with(std::mem::take);
        let top = statements(&admin).await;

        let secs = over.as_secs_f64();
        let calls = (after.answered - before.answered) as f64 / secs;
        let ideal = target as f64 / config.think.as_secs_f64();
        println!(
            "| {target} | {} | {calls:.1} | {:.0}% | {} | {} | {} | {} | {} | {:.0} | {:.2} | {} | {} | {} | {} | {} |",
            percentile(&samples.thinking, 50),
            100.0 * calls / ideal,
            ms(&window.claimed, 95),
            ms(&window.added, 50),
            ms(&window.added, 95),
            window.failed,
            window.refused,
            (after.commits - before.commits) as f64 / secs,
            (after.wal_bytes - before.wal_bytes) as f64 / secs / 1e6,
            cores(before.pg_cpu, after.pg_cpu, over),
            cores(before.own_cpu, after.own_cpu, over),
            percentile(&samples.pool_in_use, 50),
            percentile(&samples.pool_waiting, 50),
            percentile(&samples.pool_waiting, 95),
        );
        details.push_str(&format!("\n{target} runs open\n"));
        if let Some(error) = &window.first_error {
            details.push_str(&format!("  first error: {error}\n"));
        }
        let mut waits: Vec<_> = samples.sessions.iter().collect();
        waits.sort_by(|a, b| b.1.cmp(a.1));
        for (what, seen) in waits.into_iter().take(6) {
            let mean = *seen as f64 / f64::from(samples.count.max(1));
            details.push_str(&format!("  {mean:6.2} sessions  {what}\n"));
        }
        for s in top {
            details.push_str(&format!(
                "  {:8.1} calls/s  {:8.3} ms each  {:5.2} sessions busy  {}\n",
                s.calls as f64 / secs,
                s.mean_ms,
                s.total_ms / 1e3 / secs,
                s.name
            ));
        }
    }
    println!("{details}");

    // The runs still open are left in the throwaway database.
    for person in people {
        person.abort();
    }
    stop.send_replace(true);
    for process in processes {
        process.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_percentile_is_the_nearest_rank() {
        let values: Vec<u32> = (1..=100).rev().collect();
        assert_eq!(percentile(&values, 50), 50);
        assert_eq!(percentile(&values, 95), 95);
        assert_eq!(percentile(&[7], 95), 7);
        assert_eq!(percentile::<u32>(&[], 95), 0);
    }

    #[test]
    fn the_added_time_leaves_the_model_out() {
        let think = Duration::from_secs(2);
        let model: Duration = (0..5).map(|turn| think_time("run", turn, think)).sum();
        let added = Duration::from_millis(400);
        assert_eq!(added_per_turn("run", model + added * 5, 5, think), added);
        assert_eq!(added_per_turn("run", think, 5, think), Duration::ZERO);
    }

    #[test]
    fn the_filler_has_the_size_asked_for() {
        assert_eq!(filler(4_096).len(), 4_096);
        assert_eq!(filler(0), "");
        assert_ne!(filler(34)[..17], filler(34)[17..]);
    }

    #[test]
    fn a_model_call_takes_half_to_one_and_a_half_times_the_setting() {
        let think = Duration::from_secs(2);
        let times: Vec<Duration> = (0..500)
            .map(|turn| think_time("run", turn, think))
            .collect();
        assert!(
            times
                .iter()
                .all(|t| (think / 2..=think * 3 / 2).contains(t))
        );
        let mean = times.iter().sum::<Duration>() / 500;
        assert!(
            mean.abs_diff(think) < Duration::from_millis(100),
            "{mean:?}"
        );
    }

    /// A run that the agent cuts short (a limit, a call that repeats itself) would make the numbers of long runs wrong.
    #[tokio::test]
    async fn a_run_makes_every_model_call_and_every_tool_call_it_is_measured_by() {
        let config = Config {
            url: String::new(),
            steps: Vec::new(),
            replicas: 1,
            workers: 1,
            pool: 2,
            turns: 12,
            think: Duration::from_millis(50),
            tool_bytes: 64,
            warmup: Duration::ZERO,
            hold: Duration::ZERO,
            stream: true,
            local_events: true,
            notifier: false,
            watch: false,
            pg_cpu: None,
        };
        let (answered, looked) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let model: DynModel = Arc::new(ScriptedModel {
            turns: config.turns,
            think: config.think,
            stream: config.stream,
            thinking: Arc::default(),
            answered: answered.clone(),
        });
        let runtime = Runtime::builder(Arc::new(adam_core::MemoryStore::new()))
            .agent(agent(&config, model, looked.clone()))
            .build();
        let run = runtime
            .start(AGENT, user_message("go"), None)
            .await
            .unwrap();
        let ended = async {
            loop {
                let view = runtime.view(run).await.unwrap().unwrap();
                if view.status.is_terminal() {
                    return view.status;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::select! {
            status = tokio::time::timeout(Duration::from_secs(20), ended) => {
                assert_eq!(status.expect("the run ends"), RunStatus::Done);
            }
            _ = runtime.run_worker(std::future::pending()) => unreachable!("the worker has no stop"),
        }
        assert_eq!(answered.load(Relaxed), 12);
        assert_eq!(looked.load(Relaxed), 11);
    }

    #[test]
    fn the_model_asks_for_the_tool_until_its_last_turn() {
        let model = ScriptedModel {
            turns: 2,
            think: Duration::ZERO,
            stream: false,
            thinking: Arc::default(),
            answered: Arc::default(),
        };
        let mut req = ModelRequest::new("scripted");
        let first = model.answer(&req, Duration::ZERO);
        assert_eq!(first.finish, FinishReason::ToolCalls);
        req.messages = Arc::new(vec![Message::user_text("go"), first.message]);
        assert_eq!(
            model.answer(&req, Duration::ZERO).finish,
            FinishReason::Stop
        );
    }
}
