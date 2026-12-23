//! The SQL of the store's database functions that ADR
//! 0094
//! adds to the four of ADR 0082 (`sched_at`, `claim_due`, `journal_put`, `commit_run`, which stay in
//! `lib.rs`): the reads, the create, the lease calls, the listings, the push configuration calls,
//! the blob calls, the purge and the body collection (R1, P6, P7), and the memory (M1).
//!
//! The rules of decision 1: **`LANGUAGE sql`** with a `BEGIN ATOMIC` or `RETURN` body for plain SQL
//! (`STABLE` for a read, `VOLATILE` for a write, so the body is parsed and bound when the function is
//! created and a renamed column fails the migration), **PL/pgSQL `VOLATILE`** with `SET search_path
//! FROM CURRENT` only where the call needs control flow, a `RAISE` or a fresh snapshot between two
//! statements. Never `SECURITY DEFINER`. A function's output columns carry the names of the columns
//! the Rust side decodes, so each body qualifies every column it reads (`r.id`, never `id`). The
//! caller's clock is an argument. The function list lives in one place, [`run_store_functions`], and
//! a migration that changes a column under it re-creates the whole list.
//!
//! The locks (L1): a write to a run takes the run row first (`FOR NO KEY UPDATE`; `FOR KEY SHARE`
//! for a journal append, which only needs the run to exist); a write to a push configuration takes
//! that row; a claim uses `SKIP LOCKED`; a lease call is one `UPDATE` that names its owner, whose own
//! row lock is the same mode.

/// The columns of a run as a reader is served (the `served` column), the shape of the claim.
const SERVED_TABLE: &str = "id uuid, agent text, conversation_id text, parent_id uuid, status text, \
     served jsonb, wake_at timestamptz, version bigint, created_at timestamptz, \
     updated_at timestamptz";

/// What `create_run` returns: the metadata, never the state.
const METADATA_TABLE: &str = "id uuid, agent text, conversation_id text, parent_id uuid, \
     status text, wake_at timestamptz, version bigint, created_at timestamptz, \
     updated_at timestamptz";

/// What `run_header` returns: the metadata and the lease.
const HEADER_TABLE: &str = "id uuid, agent text, conversation_id text, parent_id uuid, \
     status text, wake_at timestamptz, version bigint, created_at timestamptz, \
     updated_at timestamptz, lease_until timestamptz";

const JOURNAL_TABLE: &str = "seq bigint, name text, ok boolean, payload jsonb, signature text, \
     recorded_at timestamptz";

const PUSH_TABLE: &str = "run_id uuid, id text, agent text, owner text, config jsonb, cursor jsonb, \
     state text, attempts integer, last_error text, next_attempt_at timestamptz, version bigint, \
     created_at timestamptz, updated_at timestamptz";

const LESSON_TABLE: &str = "audience text, root_cause text, remedy text, rationale text, \
     anchors jsonb, sources jsonb, review text, state text, created timestamptz, \
     updated timestamptz, retired_at timestamptz";

fn served_select(alias: &str) -> String {
    let a = alias;
    format!(
        "{a}.id, {a}.agent, {a}.conversation_id, {a}.parent_id, {a}.status, {a}.served, \
         {a}.wake_at, {a}.version, {a}.created_at, {a}.updated_at"
    )
}

fn metadata_select(alias: &str) -> String {
    let a = alias;
    format!(
        "{a}.id, {a}.agent, {a}.conversation_id, {a}.parent_id, {a}.status, {a}.wake_at, \
         {a}.version, {a}.created_at, {a}.updated_at"
    )
}

fn journal_select(alias: &str) -> String {
    let a = alias;
    format!("{a}.seq, {a}.name, {a}.ok, {a}.payload, {a}.signature, {a}.recorded_at")
}

fn push_select(alias: &str) -> String {
    let a = alias;
    format!(
        "{a}.run_id, {a}.id, {a}.agent, {a}.owner, {a}.config, {a}.cursor, {a}.state, \
         {a}.attempts, {a}.last_error, {a}.next_attempt_at, {a}.version, {a}.created_at, \
         {a}.updated_at"
    )
}

fn lesson_select(alias: &str) -> String {
    let a = alias;
    format!(
        "{a}.audience, {a}.root_cause, {a}.remedy, {a}.rationale, {a}.anchors, {a}.sources, \
         {a}.review, {a}.state, {a}.created, {a}.updated, {a}.retired_at"
    )
}

/// The order a migration creates them in. The four of ADR 0082 come first, from `lib.rs`.
///
/// The old signature of `commit_run` (phase A of ADR 0094, which added `in_body_from`) is dropped
/// first, so an upgraded database holds no stale overload.
pub(crate) fn run_store_functions(p: &str) -> Vec<String> {
    let runs = format!("{p}runs");
    let journal = format!("{p}journal");
    let push = format!("{p}push");
    let body = format!("{p}body");
    let blob = format!("{p}blob");
    let run_blob = format!("{p}run_blob");
    vec![
        // --- reads (R1) ------------------------------------------------------------------
        read_run(p, &runs, "load_run"),
        read_run(p, &runs, "load_head"),
        run_header(p, &runs),
        open_run(p, &runs),
        journal_get(p, &journal),
        journal_list(p, &journal),
        lease_until(p, &runs),
        activity(p, &runs),
        activity_epochs(p, &runs),
        activity_by_epoch(p, &runs),
        list_runs(p, &runs, true),
        list_runs(p, &runs, false),
        count_runs(p, &runs, true),
        count_runs(p, &runs, false),
        body_list(p, &body),
        push_list(p, &push),
        blob_stored(p, &blob),
        get_blob(p, &blob),
        // --- writes (R1) -----------------------------------------------------------------
        create_run(p, &runs),
        renew_lease(p, &runs),
        release_lease(p, &runs),
        push_put(p, &push),
        push_delete(p, &push),
        put_blob(p, &blob),
        // --- push claim and commit (P6) --------------------------------------------------
        push_claim_due(p, &push),
        push_commit(p, &push),
        // --- purge, sweep and collection (P7) --------------------------------------------
        purge_finished(p, &runs, &blob, &run_blob),
        purge_blobs(p, &blob, &run_blob),
        gc_body(p, &runs, &body),
    ]
}

fn read_run(p: &str, runs: &str, name: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}{name}(in_id uuid)
         RETURNS TABLE ({SERVED_TABLE})
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT {} FROM {runs} r WHERE r.id = in_id;
         END",
        served_select("r")
    )
}

fn run_header(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}run_header(in_id uuid)
         RETURNS TABLE ({HEADER_TABLE})
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.wake_at, r.version,
                    r.created_at, r.updated_at, r.lease_until
               FROM {runs} r WHERE r.id = in_id;
         END"
    )
}

fn open_run(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}open_run(in_agent text, in_conversation_id text)
         RETURNS TABLE ({SERVED_TABLE})
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT {} FROM {runs} r
              WHERE r.agent = in_agent AND r.conversation_id = in_conversation_id
                AND r.status IN ('runnable', 'parked');
         END",
        served_select("r")
    )
}

fn journal_get(p: &str, journal: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}journal_get(in_run uuid, in_seq bigint)
         RETURNS TABLE ({JOURNAL_TABLE})
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT {} FROM {journal} j WHERE j.run_id = in_run AND j.seq = in_seq;
         END",
        journal_select("j")
    )
}

fn journal_list(p: &str, journal: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}journal_list(in_run uuid)
         RETURNS TABLE ({JOURNAL_TABLE})
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT {} FROM {journal} j WHERE j.run_id = in_run ORDER BY j.seq;
         END",
        journal_select("j")
    )
}

/// The lease end of a run, `NULL` for no lease and for no run (the caller's answer is the same).
fn lease_until(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}lease_until(in_id uuid)
         RETURNS timestamptz
         LANGUAGE sql STABLE
         RETURN (SELECT r.lease_until FROM {runs} r WHERE r.id = in_id)"
    )
}

fn activity(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}activity(in_agents text[], in_now timestamptz)
         RETURNS TABLE (busy bigint, next_due_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT count(*) FILTER (WHERE r.lease_until > in_now),
                    min(r.sched_at) FILTER (WHERE r.lease_until IS NULL OR r.lease_until <= in_now)
               FROM {runs} r WHERE r.sched_at IS NOT NULL AND r.agent = ANY(in_agents);
         END"
    )
}

/// `<prefix>activity_epochs(agents)` (schema version 15, ANR-1575): the open runs of `agents`,
/// runnable or parked, counted by the journal epoch they started on (`replay_epoch`), ascending.
/// A parked run with no wake time is open and counts: a rolling deploy must not retire an old
/// workload under it.
fn activity_epochs(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}activity_epochs(in_agents text[])
         RETURNS TABLE (replay_epoch bigint, open_runs bigint)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.replay_epoch, count(*)
               FROM {runs} r
              WHERE r.status IN ('runnable', 'parked') AND r.agent = ANY(in_agents)
              GROUP BY r.replay_epoch ORDER BY r.replay_epoch;
         END"
    )
}

/// `<prefix>activity_by_epoch(agents, now)` (schema version 17): [`activity`] and
/// [`activity_epochs`] in **one pass** over the open runs of `agents`, which is what
/// `Store::activity` calls. One row for each journal epoch with open runs, none when no run is
/// open: its busy runs, the earliest time one of the others is due, and its open runs. A run with a
/// `sched_at` is open (`sched_at` is `NULL` for done and failed), so the filter on the status loses
/// none of them. The two older functions stay for the binaries of the release before, which call
/// them during a rolling deploy; they are dropped a release later.
fn activity_by_epoch(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}activity_by_epoch(in_agents text[], in_now timestamptz)
         RETURNS TABLE (replay_epoch bigint, busy bigint, next_due_at timestamptz, open_runs bigint)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.replay_epoch,
                    count(*) FILTER (WHERE r.sched_at IS NOT NULL AND r.lease_until > in_now),
                    min(r.sched_at) FILTER (WHERE r.lease_until IS NULL OR r.lease_until <= in_now),
                    count(*)
               FROM {runs} r
              WHERE r.status IN ('runnable', 'parked') AND r.agent = ANY(in_agents)
              GROUP BY r.replay_epoch;
         END"
    )
}

/// The conversation condition of a listing: a prefix is a range of the "C" collation the index
/// serves plus an exact `starts_with`, so the range may be wide but never wrong; an exact scope is
/// one equality. Two functions, so each keeps its own plan.
fn scope_condition(prefix: bool) -> &'static str {
    if prefix {
        "r.conversation_id COLLATE \"C\" >= in_scope AND r.conversation_id COLLATE \"C\" < in_upper
                AND starts_with(r.conversation_id, in_scope)"
    } else {
        "r.conversation_id COLLATE \"C\" = in_scope"
    }
}

fn scope_arguments(prefix: bool) -> &'static str {
    if prefix {
        "in_scope text, in_upper text"
    } else {
        "in_scope text"
    }
}

fn scope_name(prefix: bool) -> &'static str {
    if prefix { "prefix" } else { "exact" }
}

/// `list_runs_prefix` and `list_runs_exact` (agent, statuses or `NULL`, updated since or `NULL`,
/// the position to continue after or `NULL`, the limit, the scope, and for a prefix the first text
/// above every text that starts with it).
fn list_runs(p: &str, runs: &str, prefix: bool) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}list_runs_{}(
             in_agent text, in_statuses text[], in_since timestamptz, in_after_at timestamptz,
             in_after_id uuid, in_limit bigint, {})
         RETURNS TABLE ({SERVED_TABLE})
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT {} FROM {runs} r
              WHERE r.agent = in_agent
                AND {}
                AND (in_statuses IS NULL OR r.status = ANY(in_statuses))
                AND (in_since IS NULL OR r.updated_at >= in_since)
                AND (in_after_at IS NULL OR (r.updated_at, r.id) < (in_after_at, in_after_id))
              ORDER BY r.updated_at DESC, r.id DESC
              LIMIT in_limit;
         END",
        scope_name(prefix),
        scope_arguments(prefix),
        served_select("r"),
        scope_condition(prefix)
    )
}

fn count_runs(p: &str, runs: &str, prefix: bool) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}count_runs_{}(
             in_agent text, in_statuses text[], in_since timestamptz, {})
         RETURNS bigint
         LANGUAGE sql STABLE
         RETURN (SELECT count(*) FROM {runs} r
                  WHERE r.agent = in_agent
                    AND {}
                    AND (in_statuses IS NULL OR r.status = ANY(in_statuses))
                    AND (in_since IS NULL OR r.updated_at >= in_since))",
        scope_name(prefix),
        scope_arguments(prefix),
        scope_condition(prefix)
    )
}

fn body_list(p: &str, body: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}body_list(in_run uuid, in_generation uuid)
         RETURNS TABLE (idx integer, message jsonb)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT b.idx, b.message FROM {body} b
              WHERE b.run_id = in_run AND b.generation = in_generation
              ORDER BY b.idx;
         END"
    )
}

fn push_list(p: &str, push: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}push_list(in_run uuid)
         RETURNS TABLE ({PUSH_TABLE})
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT {} FROM {push} c WHERE c.run_id = in_run ORDER BY c.id;
         END",
        push_select("c")
    )
}

fn blob_stored(p: &str, blob: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}blob_stored(in_digest text)
         RETURNS boolean
         LANGUAGE sql STABLE
         RETURN EXISTS (SELECT 1 FROM {blob} b WHERE b.digest = in_digest)"
    )
}

fn get_blob(p: &str, blob: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}get_blob(in_digest text)
         RETURNS bytea
         LANGUAGE sql STABLE
         RETURN (SELECT b.bytes FROM {blob} b WHERE b.digest = in_digest)"
    )
}

/// `create_run(id, agent, conversation, parent, status, state, wake_at, now)`: one insert. A
/// duplicate id or a second open run of a conversation is the server's unique violation, which the
/// caller maps by the constraint's name; a missing parent is not checked (there is no foreign key).
fn create_run(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}create_run(
             in_id uuid, in_agent text, in_conversation_id text, in_parent_id uuid,
             in_status text, in_state jsonb, in_wake_at timestamptz, in_now timestamptz)
         RETURNS TABLE ({METADATA_TABLE})
         LANGUAGE sql
         BEGIN ATOMIC
             INSERT INTO {runs} AS r (id, agent, conversation_id, parent_id, status, state, wake_at,
                                      sched_at, version, created_at, updated_at)
             VALUES (in_id, in_agent, in_conversation_id, in_parent_id, in_status, in_state,
                     in_wake_at, {p}sched_at(in_status, in_wake_at, in_now), 1, in_now, in_now)
             RETURNING {};
         END",
        metadata_select("r")
    )
}

/// `renew_lease(id, worker, now, until)`: extends a lease the worker still holds. One `UPDATE`: the
/// row lock is its own (`FOR NO KEY UPDATE`: no key column changes), and the owner and the expiry
/// are rechecked after a wait, so a worker whose lease ended, or was taken, renews nothing.
fn renew_lease(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}renew_lease(
             in_id uuid, in_worker text, in_now timestamptz, in_until timestamptz)
         RETURNS boolean
         LANGUAGE sql
         BEGIN ATOMIC
             WITH renewed AS (
                 UPDATE {runs} r SET lease_until = in_until
                  WHERE r.id = in_id AND r.lease_owner = in_worker AND r.lease_until > in_now
              RETURNING r.id)
             SELECT EXISTS (SELECT 1 FROM renewed);
         END"
    )
}

/// `release_lease(id, worker)`: clears the lease of the worker that holds it, and no other's.
fn release_lease(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}release_lease(in_id uuid, in_worker text)
         RETURNS void
         LANGUAGE sql
         BEGIN ATOMIC
             UPDATE {runs} r SET lease_owner = NULL, lease_until = NULL
              WHERE r.id = in_id AND r.lease_owner = in_worker;
         END"
    )
}

/// `push_put(run, id, agent, owner, config, cursor, now)`: creates the configuration, or replaces
/// the one with this `(run, id)` and bumps its version (one upsert; the conflicting row is locked by
/// it). A missing run is the foreign key's `23503`, which the caller maps to `NotFound`.
fn push_put(p: &str, push: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}push_put(
             in_run uuid, in_id text, in_agent text, in_owner text, in_config jsonb,
             in_cursor jsonb, in_now timestamptz)
         RETURNS TABLE ({PUSH_TABLE})
         LANGUAGE sql
         BEGIN ATOMIC
             INSERT INTO {push} AS c (run_id, id, agent, owner, config, cursor, state, attempts,
                                      last_error, next_attempt_at, version, created_at, updated_at)
             VALUES (in_run, in_id, in_agent, in_owner, in_config, in_cursor, 'active', 0, NULL,
                     in_now, 1, in_now, in_now)
             ON CONFLICT (run_id, id) DO UPDATE
                SET agent = EXCLUDED.agent, owner = EXCLUDED.owner, config = EXCLUDED.config,
                    cursor = EXCLUDED.cursor, state = 'active', attempts = 0, last_error = NULL,
                    next_attempt_at = EXCLUDED.next_attempt_at, lease_owner = NULL,
                    lease_until = NULL, version = c.version + 1, updated_at = EXCLUDED.updated_at
             RETURNING {};
         END",
        push_select("c")
    )
}

fn push_delete(p: &str, push: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}push_delete(in_run uuid, in_id text)
         RETURNS boolean
         LANGUAGE sql
         BEGIN ATOMIC
             WITH gone AS (DELETE FROM {push} c WHERE c.run_id = in_run AND c.id = in_id
                           RETURNING c.id)
             SELECT EXISTS (SELECT 1 FROM gone);
         END"
    )
}

/// `put_blob(digest, bytes, now)`: the bytes behind a digest never change, so a second put of it is
/// one no-op. The size is the bytes' own length; the table's `CHECK`s refuse a malformed digest.
fn put_blob(p: &str, blob: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}put_blob(in_digest text, in_bytes bytea, in_now timestamptz)
         RETURNS void
         LANGUAGE sql
         BEGIN ATOMIC
             INSERT INTO {blob} (digest, bytes, size, created_at)
             VALUES (in_digest, in_bytes, octet_length(in_bytes), in_now)
             ON CONFLICT (digest) DO NOTHING;
         END"
    )
}

/// `push_claim_due(agents, now, limit, worker, until)` (slice P6): the active configurations of
/// `agents` due at `now` whose lease is free or ended, earliest first, locked with `SKIP LOCKED`
/// so a claim never waits for a row another worker holds, leased to the worker and returned in
/// claim order (`next_attempt_at`, `run_id`, `id`).
fn push_claim_due(p: &str, push: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}push_claim_due(
             in_agents text[], in_now timestamptz, in_limit bigint, in_worker text,
             in_until timestamptz)
         RETURNS TABLE ({PUSH_TABLE})
         LANGUAGE sql
         BEGIN ATOMIC
             WITH due AS (
                 SELECT d.run_id, d.id FROM {push} d
                  WHERE d.agent = ANY(in_agents) AND d.state = 'active'
                    AND d.next_attempt_at <= in_now
                    AND (d.lease_until IS NULL OR d.lease_until <= in_now)
                  ORDER BY d.next_attempt_at, d.run_id, d.id
                  LIMIT in_limit
                  FOR NO KEY UPDATE SKIP LOCKED
             ), claimed AS (
                 UPDATE {push} c SET lease_owner = in_worker, lease_until = in_until
                   FROM due
                  WHERE c.run_id = due.run_id AND c.id = due.id
              RETURNING {}
             )
             SELECT {} FROM claimed c ORDER BY c.next_attempt_at, c.run_id, c.id;
         END",
        push_select("c"),
        push_select("c")
    )
}

/// `push_commit(run, id, expected, state, cursor, attempts, last_error, next_attempt_at, now)`
/// (slice P6): records one delivery's progress. PL/pgSQL, `VOLATILE`: it locks the configuration
/// (`FOR NO KEY UPDATE`) and compares the version after the lock, so a commit that lost a race is
/// the answer `conflict` with the version that won, a missing configuration is `missing`, and
/// nothing is written for either. The update clears the lease. `AD003` if the guarded update
/// finds no row, which the lock makes unreachable.
fn push_commit(p: &str, push: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}push_commit(
             in_run uuid, in_id text, in_expected bigint, in_state text, in_cursor jsonb,
             in_attempts integer, in_last_error text, in_next_attempt_at timestamptz,
             in_now timestamptz)
         RETURNS TABLE (outcome text, actual bigint, {PUSH_TABLE})
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         DECLARE
             v_version bigint;
         BEGIN
             SELECT c.version INTO v_version FROM {push} c
              WHERE c.run_id = in_run AND c.id = in_id FOR NO KEY UPDATE;
             IF NOT FOUND THEN
                 outcome := 'missing';
                 RETURN NEXT;
                 RETURN;
             END IF;
             IF v_version <> in_expected THEN
                 outcome := 'conflict';
                 actual := v_version;
                 RETURN NEXT;
                 RETURN;
             END IF;
             UPDATE {push} c
                SET state = in_state, cursor = in_cursor, attempts = in_attempts,
                    last_error = in_last_error, next_attempt_at = in_next_attempt_at,
                    version = c.version + 1, updated_at = in_now, lease_owner = NULL,
                    lease_until = NULL
              WHERE c.run_id = in_run AND c.id = in_id AND c.version = in_expected
          RETURNING {}
               INTO run_id, id, agent, owner, config, cursor, state, attempts, last_error,
                    next_attempt_at, version, created_at, updated_at;
             IF NOT FOUND THEN
                 RAISE EXCEPTION 'push configuration %/% moved under its own lock', in_run, in_id
                       USING ERRCODE = 'AD003';
             END IF;
             outcome := 'ok';
             RETURN NEXT;
         END
         $fn$",
        push_select("c")
    )
}

/// `purge_finished(agent, before, limit)` (slice P7): one batch of the retention sweep. Deletes up
/// to `limit` finished runs of `agent` last updated before `before` (their journals, bodies,
/// references and push configurations cascade; `SKIP LOCKED`, so concurrent sweepers share the
/// work), then up to `limit` blobs written before `before` that no run references, and returns both
/// counts. PL/pgSQL, because the blob sweep must see the references the first statement deleted.
/// The caller repeats while either count reaches `limit`: the loop commits between batches, so it
/// stays in Rust (ADR 0082,
/// decision 6; `tests/purge.rs` shows why).
fn purge_finished(p: &str, runs: &str, blob: &str, run_blob: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}purge_finished(
             in_agent text, in_before timestamptz, in_limit bigint)
         RETURNS TABLE (purged_runs bigint, purged_blobs bigint)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         BEGIN
             DELETE FROM {runs}
              WHERE id IN (SELECT r.id FROM {runs} r
                            WHERE r.agent = in_agent AND r.status IN ('done', 'failed')
                              AND r.updated_at < in_before
                            LIMIT in_limit
                            FOR UPDATE SKIP LOCKED);
             GET DIAGNOSTICS purged_runs = ROW_COUNT;
             DELETE FROM {blob}
              WHERE digest IN (SELECT b.digest FROM {blob} b
                                WHERE b.created_at < in_before
                                  AND NOT EXISTS (SELECT 1 FROM {run_blob} x WHERE x.digest = b.digest)
                                LIMIT in_limit);
             GET DIAGNOSTICS purged_blobs = ROW_COUNT;
             RETURN NEXT;
         END
         $fn$"
    )
}

/// `purge_blobs(before, limit)` (slice P7): one batch of the blob sweep, the count deleted.
fn purge_blobs(p: &str, blob: &str, run_blob: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}purge_blobs(in_before timestamptz, in_limit bigint)
         RETURNS bigint
         LANGUAGE sql
         BEGIN ATOMIC
             WITH gone AS (
                 DELETE FROM {blob}
                  WHERE digest IN (SELECT b.digest FROM {blob} b
                                    WHERE b.created_at < in_before
                                      AND NOT EXISTS (SELECT 1 FROM {run_blob} x
                                                       WHERE x.digest = b.digest)
                                    LIMIT in_limit)
              RETURNING digest)
             SELECT count(*) FROM gone;
         END"
    )
}

/// `gc_body(run, keep, before)` (slice P7): deletes the generations of a run other than `keep`
/// written before `before`, the count deleted. When there is something to delete the run row is
/// locked first (`FOR NO KEY UPDATE`), the order every write to a run takes, and the delete runs
/// after the wait; when there is nothing it returns 0 without the lock, which would make a call
/// that writes nothing a write transaction (an xid and a WAL flush: 94 to 160 µs in phase F).
/// PL/pgSQL on purpose: a `BEGIN ATOMIC` body is planned again by every call, a PL/pgSQL one is
/// planned once per session (phase G: 160 to about 100 µs with the same statements).
fn gc_body(p: &str, runs: &str, body: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}gc_body(
             in_run uuid, in_keep uuid, in_before timestamptz)
         RETURNS bigint
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         DECLARE
             v_gone bigint;
         BEGIN
             -- the generation the head names is never collected, whatever `in_keep` is
             IF NOT EXISTS (SELECT 1 FROM {body} c
                             WHERE c.run_id = in_run AND c.generation <> in_keep
                               AND c.generation::text IS DISTINCT FROM
                                   (SELECT r.head->'body'->>'generation' FROM {runs} r WHERE r.id = in_run)
                               AND c.written_at < in_before) THEN
                 RETURN 0;
             END IF;
             PERFORM 1 FROM {runs} r WHERE r.id = in_run FOR NO KEY UPDATE;
             IF NOT FOUND THEN
                 RETURN 0;
             END IF;
             DELETE FROM {body} b
              WHERE b.run_id = in_run AND b.generation <> in_keep
                AND b.generation::text IS DISTINCT FROM
                    (SELECT r.head->'body'->>'generation' FROM {runs} r WHERE r.id = in_run)
                AND b.written_at < in_before;
             GET DIAGNOSTICS v_gone = ROW_COUNT;
             RETURN v_gone;
         END
         $fn$"
    )
}

/// The functions of the memory (ADR 0081,
/// ADR 0094 M1), created beside `<prefix>memory_lesson` by every migration and by `PgMemory`'s own.
pub(crate) fn memory_functions(p: &str) -> Vec<String> {
    let t = format!("{p}memory_lesson");
    vec![
        // The freshest first, then by root cause so the answer is stable.
        format!(
            "CREATE OR REPLACE FUNCTION {p}memory_recall(in_scope text, in_audience text)
             RETURNS TABLE ({LESSON_TABLE})
             LANGUAGE sql STABLE
             BEGIN ATOMIC
                 SELECT {} FROM {t} l
                  WHERE l.scope = in_scope AND l.audience = in_audience AND l.state = 'active'
                  ORDER BY l.updated DESC, l.root_cause ASC;
             END",
            lesson_select("l")
        ),
        memory_record(p, &t),
        memory_retire(p, &t),
    ]
}

/// `memory_record(.., limit)`: one record, the audience limit **inside** it. PL/pgSQL `VOLATILE`:
/// it takes the advisory lock of `(scope, audience)` first (the rows may not exist yet, so there is
/// no row to lock), then counts what the audience serves and whether this key is among it, with a
/// fresh snapshot taken after the wait; a lesson that is not already served is refused as the
/// outcome `full` when the audience serves `limit` of them, and nothing is written. Otherwise the
/// upsert keeps the stored creation time, so a retried approval is one lesson, and clears
/// `retired_at`, so an approval of a retired lesson serves it again.
fn memory_record(p: &str, t: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}memory_record(
             in_scope text, in_audience text, in_root_cause text, in_remedy text,
             in_rationale text, in_anchors jsonb, in_sources jsonb, in_review text,
             in_state text, in_created timestamptz, in_updated timestamptz, in_limit bigint)
         RETURNS TABLE (outcome text, {LESSON_TABLE})
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         DECLARE
             v_served bigint;
             v_mine text;
         BEGIN
             PERFORM pg_advisory_xact_lock(hashtextextended(in_scope || chr(31) || in_audience, 0));
             SELECT count(*) FILTER (WHERE l.state = 'active'),
                    max(l.state) FILTER (WHERE l.root_cause = in_root_cause)
               INTO v_served, v_mine
               FROM {t} l WHERE l.scope = in_scope AND l.audience = in_audience;
             IF v_mine IS DISTINCT FROM 'active' AND v_served >= in_limit THEN
                 outcome := 'full';
                 RETURN NEXT;
                 RETURN;
             END IF;
             INSERT INTO {t} AS l (scope, audience, root_cause, remedy, rationale, anchors, sources,
                                   review, state, created, updated, retired_at)
             VALUES (in_scope, in_audience, in_root_cause, in_remedy, in_rationale, in_anchors,
                     in_sources, in_review, in_state, in_created, in_updated, NULL)
             ON CONFLICT (scope, audience, root_cause) DO UPDATE
                SET remedy = EXCLUDED.remedy, rationale = EXCLUDED.rationale,
                    anchors = EXCLUDED.anchors, sources = EXCLUDED.sources,
                    review = EXCLUDED.review, state = EXCLUDED.state,
                    updated = EXCLUDED.updated, retired_at = NULL, created = l.created
             RETURNING {}
                  INTO audience, root_cause, remedy, rationale, anchors, sources, review, state,
                       created, updated, retired_at;
             outcome := 'ok';
             RETURN NEXT;
         END
         $fn$",
        lesson_select("l")
    )
}

/// `memory_retire(scope, audience, root cause, at)`: takes the same advisory lock `memory_record`
/// takes, then retires unless already retired (then `retired_at` and `updated` stay, so retiring
/// twice is one retirement) and returns the stored row; no row for a lesson that does not exist.
/// PL/pgSQL: the update needs the snapshot taken after the lock, so it sees a record that held it.
fn memory_retire(p: &str, t: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}memory_retire(
             in_scope text, in_audience text, in_root_cause text, in_at timestamptz)
         RETURNS TABLE ({LESSON_TABLE})
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         BEGIN
             PERFORM pg_advisory_xact_lock(hashtextextended(in_scope || chr(31) || in_audience, 0));
             UPDATE {t} l
                SET state = 'retired', retired_at = COALESCE(l.retired_at, in_at),
                    updated = CASE WHEN l.state = 'retired' THEN l.updated ELSE in_at END
              WHERE l.scope = in_scope AND l.audience = in_audience AND l.root_cause = in_root_cause
          RETURNING {}
               INTO audience, root_cause, remedy, rationale, anchors, sources, review, state,
                    created, updated, retired_at;
             IF FOUND THEN
                 RETURN NEXT;
             END IF;
         END
         $fn$",
        lesson_select("l")
    )
}
