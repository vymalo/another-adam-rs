//! Kills (ADR 0095, T3b, layer 3): the server killed after acknowledged commits, and a client process killed in the middle of a commit.
//!
//! * **The server.** [`acknowledged_writes_survive_a_server_kill`] writes, reads back what it was told is written, kills the database
//!   container (`SIGKILL`), checks a call while it is down is a retryable error and does not hang, starts it again, waits for the pool
//!   to work again (no restart of the store), and checks **every acknowledged write is there**. The container is the test's own: its name
//!   is in a variable (`ADAM_TEST_POSTGRES_CONTAINER`, `ADAM_TEST_MONGODB_CONTAINER`), and the tool is `docker`, or `podman` if there is
//!   no docker, or `ADAM_TEST_CONTAINER_CLI`.
//! * **The client.** [`a_killed_client_leaves_the_state_before_or_after`] runs a child process (the test binary itself, running the
//!   helper test the macro generates) that commits a chain of versions and prints each version it is told is committed, and kills it with
//!   `SIGKILL` after a few. The run must hold the last version it printed, or the one after it (a commit that landed whose acknowledgement
//!   was never printed), whole: the state of that version and its transcript. The instant of the kill is not controlled, and the assertion
//!   holds for every instant, so the test cannot be flaky: it can only find a state that is neither.

use std::process::Stdio;
use std::time::Duration;

use adam_core::{
    BlobId, BodyRow, BodyWrite, DynStore, JournalEntry, NewRun, RunId, RunRecord, RunStatus,
    RunUpdate, WriteKey,
};
use adam_error::Classify;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, BufReader};
use uuid::Uuid;

/// The container tool a test uses: `ADAM_TEST_CONTAINER_CLI`, else `docker`, else `podman`.
pub fn container_cli() -> String {
    if let Ok(cli) = std::env::var("ADAM_TEST_CONTAINER_CLI")
        && !cli.is_empty()
    {
        return cli;
    }
    let has = |tool: &str| {
        std::process::Command::new(tool)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if has("docker") { "docker" } else { "podman" }.to_owned()
}

/// A container the test may kill and start again: the database's own, started for the test.
#[derive(Clone, Debug)]
pub struct Container {
    cli: String,
    name: String,
}

impl Container {
    /// The container named by the variable `var`, or `None` (a skip, or a failure under `ADAM_TEST_REQUIRE_TOXIPROXY=1`).
    pub fn from_env(var: &str) -> Option<Self> {
        match std::env::var(var) {
            Ok(name) if !name.is_empty() => Some(Self {
                cli: container_cli(),
                name,
            }),
            _ => {
                crate::proxy::skipped(&format!("{var} is not set (the container to kill)"));
                None
            }
        }
    }

    async fn run(&self, verb: &str) {
        let out = tokio::process::Command::new(&self.cli)
            .args([verb, &self.name])
            .output()
            .await
            .unwrap_or_else(|e| panic!("{} {verb} {}: {e}", self.cli, self.name));
        assert!(
            out.status.success(),
            "{} {verb} {} failed: {}",
            self.cli,
            self.name,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// `SIGKILL` the container's main process: no shutdown, no flush the server did not already do.
    pub async fn kill(&self) {
        self.run("kill").await;
    }

    /// Start it again, with the files it had.
    pub async fn start(&self) {
        self.run("start").await;
    }
}

/// Call `probe` every 250 ms until it returns `true`, at most `limit`.
///
/// # Panics
///
/// When it never does: `what` is the message.
pub async fn wait_until<F, Fut>(what: &str, limit: Duration, mut probe: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let end = tokio::time::Instant::now() + limit;
    loop {
        if probe().await {
            return;
        }
        assert!(
            tokio::time::Instant::now() < end,
            "gave up after {limit:?} waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn agent(tag: &str) -> String {
    format!("kill-{tag}-{}", Uuid::new_v4().simple())
}

/// The commit that takes a run from version `i` to `i + 1`: state `{"i": i}`, a head and, in a store that keeps bodies, a transcript of
/// `i` rows (the whole transcript; the first commit names the generation, the others append to it).
fn chain(store: &DynStore, tag: &str, i: u64, generation: Uuid) -> RunUpdate {
    let mut update = RunUpdate::new(RunStatus::Runnable, json!({ "i": i }))
        .write_key(WriteKey::new(format!("{tag}-{i}")));
    if store.keeps_bodies() {
        let rows = (0..i)
            .map(|idx| BodyRow {
                idx: u32::try_from(idx).unwrap_or(u32::MAX),
                message: json!({ "role": "user", "text": format!("m{idx}") }),
            })
            .collect();
        update = update
            .head(json!({ "v": 5, "agent": { "t": i }, "body": { "generation": null, "len": i } }))
            .body(BodyWrite {
                generation: (i == 1).then_some(generation),
                rows,
                writer: Uuid::new_v4(),
            });
    }
    update
}

/// Check that `run` holds the commit chain up to `k` whole: version `k + 1`, state `{"i": k}`, and the first `k` rows of the transcript.
async fn holds_chain(store: &DynStore, run: RunId, generation: Uuid, k: u64) -> Result<(), String> {
    let rec: RunRecord = store
        .load_run(run)
        .await
        .map_err(|e| format!("load_run: {e}"))?
        .ok_or("the run is gone")?;
    if rec.version != k + 1 {
        return Err(format!(
            "version {} where {} was expected",
            rec.version,
            k + 1
        ));
    }
    // A store that keeps bodies reads the head back as the state: the head the commit wrote names `t: k`.
    let seen = if store.keeps_bodies() {
        rec.state.pointer("/agent/t").cloned()
    } else {
        rec.state.get("i").cloned()
    };
    if seen != Some(json!(k)) {
        return Err(format!(
            "state {} where the commit of {k} was expected",
            rec.state
        ));
    }
    if store.keeps_bodies() {
        let rows = store
            .body_list(run, generation)
            .await
            .map_err(|e| format!("body_list: {e}"))?;
        let have = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        if have < k {
            return Err(format!(
                "the head names {k} transcript rows and the store holds {have}: a head without its body"
            ));
        }
        for (idx, row) in rows
            .iter()
            .take(usize::try_from(k).unwrap_or(0))
            .enumerate()
        {
            let want = json!({ "role": "user", "text": format!("m{idx}") });
            if row.message != want {
                return Err(format!(
                    "row {idx} is {} where {want} was expected",
                    row.message
                ));
            }
        }
    }
    Ok(())
}

/// Write, kill the server, start it, and read back: every acknowledged write must be there (ADR 0095, T3b).
///
/// Five runs get a chain of six commits each (a head, a transcript and a write key), a journal entry and a blob; every call
/// that answered is a write the store acknowledged. The server is killed; a call made while it is down must fail with a retryable
/// class within 30 s; it is started; the **same store** is polled until a call works (the pool recovers with no restart of
/// the program); every acknowledged write is then read back; and one more commit lands.
///
/// # Panics
///
/// When an acknowledged write is gone, a call hangs or fails with a class a caller would not retry, or the store does not recover in 120 s.
pub async fn acknowledged_writes_survive_a_server_kill(store: DynStore, container: Container) {
    store.migrate().await.expect("migrate");
    let tag = agent("server");
    let blob_bytes = format!("blob of {tag}").into_bytes();
    let digest: [u8; 32] = Sha256::digest(&blob_bytes).into();
    let blob = BlobId::from_sha256(&digest);
    if store.keeps_blobs() {
        store.put_blob(&blob, &blob_bytes).await.expect("put_blob");
    }
    let mut runs = Vec::new();
    for n in 0..5 {
        let run = store
            .create_run(NewRun::new(&tag, json!({})))
            .await
            .expect("create_run");
        let generation = Uuid::new_v4();
        let key = format!("{tag}-{n}");
        for i in 1..=6 {
            let mut update = chain(&store, &key, i, generation);
            if i == 6 && store.keeps_blobs() {
                update = update.blobs(vec![blob.clone()]);
            }
            store
                .commit_run(run.id, i, update)
                .await
                .unwrap_or_else(|e| panic!("commit {i} of run {n} before the kill: {e}"));
        }
        store
            .journal_put(run.id, JournalEntry::ok(0, "step", json!({ "n": n })))
            .await
            .expect("journal_put");
        runs.push((run.id, generation));
    }

    container.kill().await;

    // The server is down: a call fails, soon, with a class a caller retries.
    let down = tokio::time::timeout(Duration::from_secs(30), store.load_run(runs[0].0))
        .await
        .expect("a call with the server down must fail, not hang");
    let err = down.expect_err("the server is down");
    assert!(
        err.is_retryable(),
        "a call with the server down has class {:?}, which a caller would not retry: {err}",
        err.class()
    );

    container.start().await;
    let first = runs[0].0;
    wait_until(
        "the store to work again after the server was started",
        Duration::from_secs(120),
        || {
            let store = store.clone();
            async move { store.load_run(first).await.is_ok() }
        },
    )
    .await;

    for (n, (run, generation)) in runs.iter().enumerate() {
        holds_chain(&store, *run, *generation, 6)
            .await
            .unwrap_or_else(|e| {
                panic!("run {n}: an acknowledged commit was lost to the kill: {e}")
            });
        let entry = store
            .journal_get(*run, 0)
            .await
            .expect("journal_get")
            .unwrap_or_else(|| {
                panic!("run {n}: an acknowledged journal entry was lost to the kill")
            });
        assert_eq!(entry.payload, json!({ "n": n }));
    }
    if store.keeps_blobs() {
        assert_eq!(
            store.get_blob(&blob).await.expect("get_blob"),
            Some(blob_bytes),
            "an acknowledged blob was lost to the kill"
        );
    }
    // And it takes writes again.
    let (run, generation) = runs[0];
    store
        .commit_run(run, 7, chain(&store, &format!("{tag}-0"), 7, generation))
        .await
        .expect("a commit after the server came back");
    holds_chain(&store, run, generation, 7)
        .await
        .expect("the commit after the server came back");
}

/// The helper the parent runs as a child: commit the chain of `run` until killed, printing `acked <i>` after each commit the store
/// answered. Does nothing unless `ADAM_KILL_CHILD_RUN` is set, so a normal run of the suite passes it trivially.
pub async fn commit_until_killed(store: DynStore) {
    let Ok(run) = std::env::var("ADAM_KILL_CHILD_RUN") else {
        return;
    };
    let run = RunId(run.parse().expect("ADAM_KILL_CHILD_RUN is a run id"));
    let generation: Uuid = std::env::var("ADAM_KILL_CHILD_GENERATION")
        .expect("ADAM_KILL_CHILD_GENERATION")
        .parse()
        .expect("a generation");
    let tag = std::env::var("ADAM_KILL_CHILD_TAG").expect("ADAM_KILL_CHILD_TAG");
    for i in 1..=100_000_u64 {
        store
            .commit_run(run, i, chain(&store, &tag, i, generation))
            .await
            .unwrap_or_else(|e| panic!("child commit {i}: {e}"));
        println!("acked {i}");
    }
}

/// Kill a client in the middle of a commit, five times at different instants, and read the run back (ADR 0095, T3b).
///
/// `child` is the name of the helper test the macro generates (it runs [`commit_until_killed`]). The parent starts the test binary
/// again as a child with that test, reads the versions it prints, and after the 12th plus a delay of 0 to 8 ms, kills it with
/// `SIGKILL`. A commit takes a few milliseconds, so the child is in the middle of one, in its call or between its commands. The
/// run must hold the last acknowledged version, or the one after it, whole.
///
/// # Panics
///
/// When the state is neither, or the child does not start.
pub async fn a_killed_client_leaves_the_state_before_or_after(store: DynStore, child: &str) {
    store.migrate().await.expect("migrate");
    let exe = std::env::current_exe().expect("the test binary");
    let mut landed = (0_u32, 0_u32);
    for (round, delay_ms) in [0_u64, 1, 2, 4, 8].into_iter().enumerate() {
        let tag = agent("client");
        let run = store
            .create_run(NewRun::new(&tag, json!({})))
            .await
            .expect("create_run");
        let generation = Uuid::new_v4();
        let mut proc = tokio::process::Command::new(&exe)
            .args(["--exact", child, "--nocapture", "--test-threads=1"])
            .env("ADAM_KILL_CHILD_RUN", run.id.0.to_string())
            .env("ADAM_KILL_CHILD_GENERATION", generation.to_string())
            .env("ADAM_KILL_CHILD_TAG", &tag)
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("start the child");
        let mut lines = BufReader::new(proc.stdout.take().expect("piped")).lines();
        let mut acked = 0_u64;
        let seen = tokio::time::timeout(Duration::from_secs(120), async {
            while let Some(line) = lines.next_line().await.expect("read the child") {
                if let Some(n) = line.strip_prefix("acked ") {
                    acked = n.trim().parse().expect("a version");
                    if acked >= 12 {
                        return true;
                    }
                }
            }
            false
        })
        .await
        .expect("the child acknowledged 12 commits within 120 s");
        assert!(seen, "the child ended before it acknowledged 12 commits");
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        proc.start_kill().expect("SIGKILL the child");
        // What it printed before it died, which the pipe still holds, was acknowledged too.
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(n) = line.strip_prefix("acked ") {
                acked = acked.max(n.trim().parse().expect("a version"));
            }
        }
        proc.wait().await.expect("reap the child");
        let at_acked = holds_chain(&store, run.id, generation, acked).await;
        let next = holds_chain(&store, run.id, generation, acked + 1).await;
        match (at_acked, next) {
            (Ok(()), _) => landed.0 += 1,
            (Err(_), Ok(())) => landed.1 += 1,
            (Err(before), Err(after)) => panic!(
                "round {round}: the client was killed after it was told version {} was committed, and the run holds neither that version nor the next, whole\n  as version {}: {before}\n  as version {}: {after}",
                acked + 1,
                acked + 1,
                acked + 2
            ),
        }
        // The store is not wedged by the dead client: the chain goes on from where it stopped.
        let version = store
            .load_run(run.id)
            .await
            .expect("load_run")
            .expect("the run")
            .version;
        store
            .commit_run(run.id, version, chain(&store, &tag, version, generation))
            .await
            .expect("a commit after the client was killed");
    }
    eprintln!(
        "{child}: five clients killed: {} left the last acknowledged commit, {} the one after it",
        landed.0, landed.1
    );
}

/// Generate the kill tests of a store (ADR 0095, T3b, layer 3).
///
/// `$make` is an `async fn() -> Option<DynStore>`: a store that talks to its database **directly**, with a short deadline for a call
/// to a server that is down (MongoDB: `serverSelectionTimeoutMS`), and `None` skips. `$container` is the name of the variable that names
/// the database's container. Three tests, and the helper the client test runs as its child (`a_commit_loop_run_as_the_child_of_the_client_kill`:
/// it does nothing unless the parent set `ADAM_KILL_CHILD_RUN`). Each test restarts or kills something, so the tests of a database are
/// one nextest group of one thread (`store-faults-<database>` in `.config/nextest.toml`).
#[macro_export]
macro_rules! store_kill_faults {
    ($make:path, container = $container:literal) => {
        #[tokio::test]
        async fn acknowledged_writes_survive_a_server_kill() {
            let _turn = $crate::proxy::proxy_lock().await;
            let Some(container) = $crate::kill::Container::from_env($container) else {
                return;
            };
            let Some(store) = $make().await else { return };
            $crate::kill::acknowledged_writes_survive_a_server_kill(store, container).await;
        }

        #[tokio::test]
        async fn a_killed_client_leaves_the_state_before_or_after() {
            let _turn = $crate::proxy::proxy_lock().await;
            let Some(store) = $make().await else { return };
            $crate::kill::a_killed_client_leaves_the_state_before_or_after(
                store,
                "a_commit_loop_run_as_the_child_of_the_client_kill",
            )
            .await;
        }

        #[tokio::test]
        async fn a_commit_loop_run_as_the_child_of_the_client_kill() {
            if std::env::var_os("ADAM_KILL_CHILD_RUN").is_none() {
                return;
            }
            let Some(store) = $make().await else { return };
            $crate::kill::commit_until_killed(store).await;
        }
    };
}
