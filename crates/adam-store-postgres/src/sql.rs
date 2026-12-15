//! The statements and the SQL text of the store's functions.

use super::*;

/// The rule of every table-name prefix: only `[a-z0-9_]`, at most 40 characters, not starting
/// with a digit. Shared by [`PgStore::with_table_prefix`] and `PgMemory::with_table_prefix`.
pub(crate) fn check_table_prefix(prefix: &str) -> StoreResult<()> {
    let valid = !prefix.is_empty()
        && prefix.len() <= 40
        && prefix
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !prefix.starts_with(|c: char| c.is_ascii_digit());
    if valid {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(format!(
            "invalid table prefix {prefix:?}"
        )))
    }
}

/// The advisory-lock key every migrator of this prefix takes: the migration transaction of
/// [`Store::migrate`] and `PgMemory::migrate`'s memory DDL (feature `memory`) are serialised by it.
pub(crate) fn migrate_lock_key(p: &str) -> String {
    format!("adam-rs:migrate:{p}")
}

/// The DDL of `<prefix>memory_lesson` (schema version 10, ADR 0081's L2): the table of L2 lessons,
/// the partial index a recall scans, and (schema version 13, ADR 0094 M1) the functions that read
/// and write it. In **every** migration ([`Sql::migrate`]), whatever the
/// `memory` feature says, and run alone by `PgMemory::migrate` (feature `memory`), under
/// [`migrate_lock_key`]'s lock. Every constraint and the index carry the table prefix, like the
/// rest of the schema.
pub(crate) fn memory_lesson_ddl(p: &str) -> Vec<Arc<str>> {
    let t = format!("{p}memory_lesson");
    [
        format!(
            "CREATE TABLE IF NOT EXISTS {t} (
                scope      TEXT        NOT NULL,
                audience   TEXT        NOT NULL,
                root_cause TEXT        NOT NULL COLLATE \"C\",
                remedy     TEXT        NOT NULL,
                rationale  TEXT        NOT NULL,
                anchors    JSONB       NOT NULL,
                sources    JSONB       NOT NULL,
                review     TEXT        NOT NULL,
                state      TEXT        NOT NULL,
                created    TIMESTAMPTZ NOT NULL,
                updated    TIMESTAMPTZ NOT NULL,
                retired_at TIMESTAMPTZ,
                CONSTRAINT {p}memory_lesson_pkey PRIMARY KEY (scope, audience, root_cause),
                CONSTRAINT {p}memory_lesson_state CHECK (state IN ('proposed', 'active', 'retired'))
            )"
        ),
        // The recall scan: one scope and audience's active lessons, the freshest first.
        format!(
            "CREATE INDEX IF NOT EXISTS {p}memory_lesson_active ON {t} (scope, audience, updated DESC, root_cause)
             WHERE state = 'active'"
        ),
    ]
    .into_iter()
    .chain(functions::memory_functions(p))
    .map(Arc::from)
    .collect()
}

/// SQL text with table names baked in, built once per store.
#[derive(Clone, Debug)]
pub(super) struct Sql {
    pub(super) runs_pkey: String,
    pub(super) open_conversation_index: String,
    pub(super) migrate: Vec<Arc<str>>,
    /// Schema version 5 part 1's DDL: the blob tables, run on their own in `upgrade_blobs`.
    pub(super) migrate_blobs: Vec<Arc<str>>,
    /// Schema version 5 part 2's DDL (schema version 6): the head columns and the body table, run
    /// on their own in `upgrade_body`.
    pub(super) migrate_body: Vec<Arc<str>>,
    /// The meta table's name with the prefix, bound to `to_regclass` before it is read.
    pub(super) meta_table: String,
    /// The runs table's name with the prefix, checked before the listing index is built.
    pub(super) runs_table: String,
    /// The advisory-lock key every migrator of this prefix takes.
    pub(super) migrate_lock: String,
    /// The listing index (schema version 4) and the SQL that builds, drops and inspects it.
    pub(super) listing_index: String,
    pub(super) listing_index_state: Arc<str>,
    pub(super) create_listing_index: Arc<str>,
    pub(super) drop_listing_index: Arc<str>,
    pub(super) drop_v3_listing_index: Arc<str>,
    pub(super) schema_version: Arc<str>,
    pub(super) insert_run: Arc<str>,
    pub(super) load_run: Arc<str>,
    pub(super) load_head: Arc<str>,
    pub(super) run_header: Arc<str>,
    pub(super) body_list: Arc<str>,
    pub(super) gc_body: Arc<str>,
    pub(super) open_run: Arc<str>,
    pub(super) journal_get: Arc<str>,
    pub(super) journal_put: Arc<str>,
    pub(super) commit_run: Arc<str>,
    pub(super) journal_list: Arc<str>,
    pub(super) claim_due: Arc<str>,
    pub(super) renew_lease: Arc<str>,
    pub(super) release_lease: Arc<str>,
    pub(super) lease_until: Arc<str>,
    pub(super) activity: Arc<str>,
    pub(super) purge: Arc<str>,
    pub(super) list_prefix: Arc<str>,
    pub(super) list_exact: Arc<str>,
    pub(super) count_prefix: Arc<str>,
    pub(super) count_exact: Arc<str>,
    pub(super) push_put: Arc<str>,
    pub(super) push_list: Arc<str>,
    pub(super) push_delete: Arc<str>,
    pub(super) push_claim: Arc<str>,
    pub(super) push_commit: Arc<str>,
    pub(super) put_blob: Arc<str>,
    pub(super) get_blob: Arc<str>,
    pub(super) blob_exists: Arc<str>,
    pub(super) purge_blobs: Arc<str>,
}

impl Sql {
    pub(super) fn new(p: &str) -> Self {
        let runs = format!("{p}runs");
        let journal = format!("{p}journal");
        let meta = format!("{p}meta");
        let push = format!("{p}push");
        let runs_pkey = format!("{p}runs_pkey");
        let open_conversation_index = format!("{p}runs_open_conversation");
        // Schema version 4's listing index, and the name schema version 3 gave it. The new name is
        // what lets the upgrade build it beside the old one and drop that one only afterwards.
        let runs_list = format!("{p}runs_list_status");
        let runs_list_v3 = format!("{p}runs_list");
        let statuses = "'runnable', 'parked', 'done', 'failed'";
        // Schema version 5, part 1: file bytes out of the run. `adam_blob` is global and
        // content-addressed; `adam_run_blob` is the append-only set of digests a run references, and
        // cascades with it. Both are also in `migrate`, for a fresh database; `upgrade_blobs` runs
        // this list on its own for a version 4 one.
        let blob = format!("{p}blob");
        let run_blob = format!("{p}run_blob");
        // Schema version 5, part 2 (schema version 6): the head is a column on `runs` (written by
        // the commit that built it, with its version); the body is one row per message of one
        // generation, keyed by position.
        let body = format!("{p}body");
        let migrate_body: Vec<Arc<str>> = [
            format!("ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS head JSONB"),
            format!("ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS head_version BIGINT"),
            format!(
                "CREATE TABLE IF NOT EXISTS {body} (
                    run_id      UUID        NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    generation  UUID        NOT NULL,
                    idx         INTEGER     NOT NULL CHECK (idx >= 0),
                    message     JSONB       NOT NULL,
                    writer      UUID        NOT NULL,
                    written_at  TIMESTAMPTZ NOT NULL,
                    PRIMARY KEY (run_id, generation, idx)
                )"
            ),
            // The body GC: superseded generations written before the cutoff.
            format!("CREATE INDEX IF NOT EXISTS {p}body_written ON {body} (written_at)"),
        ]
        .into_iter()
        .map(Arc::from)
        .collect();
        let migrate_blobs: Vec<Arc<str>> = [
            format!(
                "CREATE TABLE IF NOT EXISTS {blob} (
                    digest      TEXT        NOT NULL CHECK (digest ~ '^[0-9a-f]{{64}}$'),
                    bytes       BYTEA       NOT NULL,
                    size        BIGINT      NOT NULL CHECK (size = octet_length(bytes)),
                    created_at  TIMESTAMPTZ NOT NULL,
                    CONSTRAINT {p}blob_pkey PRIMARY KEY (digest)
                )"
            ),
            format!("CREATE INDEX IF NOT EXISTS {p}blob_gc ON {blob} (created_at)"),
            format!(
                "CREATE TABLE IF NOT EXISTS {run_blob} (
                    run_id  UUID NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    digest  TEXT NOT NULL,
                    CONSTRAINT {p}run_blob_pkey PRIMARY KEY (run_id, digest)
                )"
            ),
            // The GC asks "does any run still reference this digest"; the primary key is
            // `(run_id, digest)`, so it needs its own index.
            format!("CREATE INDEX IF NOT EXISTS {p}run_blob_digest ON {run_blob} (digest)"),
        ]
        .into_iter()
        .map(Arc::from)
        .collect();
        let mut migrate: Vec<Arc<str>> = [
            format!(
                "CREATE TABLE IF NOT EXISTS {meta} (
                    key   TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                )"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {runs} (
                    id              UUID        NOT NULL,
                    agent           TEXT        NOT NULL,
                    conversation_id TEXT,
                    parent_id       UUID,
                    status          TEXT        NOT NULL CHECK (status IN ({statuses})),
                    state           JSONB       NOT NULL,
                    wake_at         TIMESTAMPTZ,
                    sched_at        TIMESTAMPTZ,
                    version         BIGINT      NOT NULL CHECK (version > 0),
                    lease_owner     TEXT,
                    lease_until     TIMESTAMPTZ,
                    owner           TEXT,
                    head            JSONB,
                    head_version    BIGINT,
                    created_at      TIMESTAMPTZ NOT NULL,
                    updated_at      TIMESTAMPTZ NOT NULL,
                    CONSTRAINT {runs_pkey} PRIMARY KEY (id)
                )"
            ),
            // Schema version 2 -> 3: A2A push-notification configurations. Created before the
            // statements below that lock `runs` exclusively, so a migration takes its locks in the
            // order a `push_put` does (the push table, then the run it references) and the two
            // cannot deadlock.
            format!(
                "CREATE TABLE IF NOT EXISTS {push} (
                    run_id          UUID        NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    id              TEXT        NOT NULL,
                    agent           TEXT        NOT NULL,
                    owner           TEXT        NOT NULL,
                    config          JSONB       NOT NULL,
                    cursor          JSONB       NOT NULL,
                    state           TEXT        NOT NULL CHECK (state IN ('active', 'done', 'gave_up')),
                    attempts        INTEGER     NOT NULL CHECK (attempts >= 0),
                    last_error      TEXT,
                    next_attempt_at TIMESTAMPTZ NOT NULL,
                    version         BIGINT      NOT NULL CHECK (version > 0),
                    lease_owner     TEXT,
                    lease_until     TIMESTAMPTZ,
                    created_at      TIMESTAMPTZ NOT NULL,
                    updated_at      TIMESTAMPTZ NOT NULL,
                    PRIMARY KEY (run_id, id)
                )"
            ),
            // Claiming: due active configs per agent, earliest first.
            format!(
                "CREATE INDEX IF NOT EXISTS {p}push_due ON {push} (agent, next_attempt_at, run_id, id)
                 WHERE state = 'active'"
            ),
            // Schema version 1 -> 2: tables made by version 1 have no owner column.
            format!("ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS owner TEXT"),
            // Claiming: due runs per agent, earliest first.
            format!(
                "CREATE INDEX IF NOT EXISTS {p}runs_due ON {runs} (agent, sched_at, id)
                 WHERE sched_at IS NOT NULL"
            ),
            // At most one open run per conversation, enforced by the database.
            format!(
                "CREATE UNIQUE INDEX IF NOT EXISTS {open_conversation_index}
                 ON {runs} (agent, conversation_id)
                 WHERE conversation_id IS NOT NULL AND status IN ('runnable', 'parked')"
            ),
            // Retention sweeps.
            format!(
                "CREATE INDEX IF NOT EXISTS {p}runs_finished ON {runs} (agent, updated_at)
                 WHERE status IN ('done', 'failed')"
            ),
            format!("CREATE INDEX IF NOT EXISTS {p}runs_parent ON {runs} (parent_id) WHERE parent_id IS NOT NULL"),
            // Listing an owner's runs, newest first (`ListTasks`): the conversation id is compared
            // in the "C" collation, so that a prefix is a range the index can serve. `status` is
            // included so a status filter is answered from the index. A fresh database gets it
            // here; a version 3 database gets it from `upgrade_listing_index`, which builds it
            // concurrently under this name and drops the version 3 index only afterwards.
            format!(
                "CREATE INDEX IF NOT EXISTS {runs_list}
                 ON {runs} (agent, (conversation_id COLLATE \"C\"), updated_at DESC, id DESC)
                 INCLUDE (status)
                 WHERE conversation_id IS NOT NULL"
            ),
            format!(
                "CREATE TABLE IF NOT EXISTS {journal} (
                    run_id      UUID        NOT NULL REFERENCES {runs} (id) ON DELETE CASCADE,
                    seq         BIGINT      NOT NULL CHECK (seq >= 0),
                    name        TEXT        NOT NULL,
                    ok          BOOLEAN     NOT NULL,
                    payload     JSONB       NOT NULL,
                    recorded_at TIMESTAMPTZ NOT NULL,
                    signature   TEXT,
                    PRIMARY KEY (run_id, seq)
                )"
            ),
            // Schema version 11 (ADR 0068, decision 2): the runtime's signature of a journal entry,
            // nullable so a journal written before the feature replays as it is. A fresh database
            // gets the column above, **last**, because a version 10 one gets it here, at the end:
            // a fresh and an upgraded table end with the same columns in the same order.
            format!("ALTER TABLE {journal} ADD COLUMN IF NOT EXISTS signature TEXT"),
        ]
        .into_iter()
        .map(Arc::from)
        .collect();
        migrate.extend(migrate_blobs.iter().cloned());
        migrate.extend(migrate_body.iter().cloned());
        // Schema version 8 (ADR 0082, decision 12, slice P1): the served document as a virtual
        // generated column, after the head columns it reads. A catalog change only: a virtual
        // column is computed when it is read, so `ADD COLUMN` rewrites no row; it holds
        // `ACCESS EXCLUSIVE` on `runs` until the migration commits, as the other `ADD COLUMN`s of
        // this list do. A fresh database gets it here too, so a fresh and an upgraded table end
        // with the same columns in the same order. `IF NOT EXISTS` keeps a re-run a no-op, and so
        // never changes the expression of an existing column: a change to `SERVED_EXPRESSION` is
        // a version bump with `ALTER COLUMN served SET EXPRESSION AS (..)` (see its doc).
        migrate.push(Arc::from(format!(
            "ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS served JSONB
                 GENERATED ALWAYS AS ({SERVED_EXPRESSION}) VIRTUAL"
        )));
        // Schema version 7 and later (ADR 0082, decision 10): the store's functions, after every
        // table they name and before the version row, in the migration transaction. Rules:
        // * each is one statement, sent whole by `batch_execute` (one simple-protocol message), so
        //   the server parses a `BEGIN ATOMIC` body itself; never split this list on `;`;
        // * `CREATE OR REPLACE FUNCTION {p}<name>`, the table prefix in the name; `LANGUAGE sql`
        //   with a `BEGIN ATOMIC` or `RETURN` body for plain SQL, PL/pgSQL with
        //   `SET search_path FROM CURRENT` for control flow, a fresh snapshot or a `RAISE`;
        //   `SECURITY INVOKER` (the default); a refusal raises one of `adam_postgres::AdamSqlState`;
        // * a start on a current schema runs none of this, so adding, changing or dropping one
        //   bumps `SCHEMA_VERSION`; a changed contract is a new name, the old one dropped a
        //   release later; a column a SQL-standard body reads is altered only by dropping and
        //   recreating the function in the same transaction;
        // * `tests/functions.rs` lists every function and calls it on a fresh database.
        // Slices P0 and P1 create none (P1 adds the `served` column, above); P2 adds the claim.
        // Schema version 12 adds `last_write_key` (K1, ADR 0094) after `served`, so a fresh and an
        // upgraded table end with the same columns in the same order, and the functions of P3 to
        // P5: `sched_at`, `journal_put` and `commit_run`. The column comes before the functions
        // that name it.
        migrate.push(Arc::from(format!(
            "ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS last_write_key TEXT"
        )));
        // Schema version 15 (ANR-1575, ADR 0076): the journal epoch a run started on, a virtual
        // generated column read from the head, else the state, after `last_write_key` and before
        // the functions that read it. Nothing is stored twice, and no write path can forget it.
        migrate.push(Arc::from(format!(
            "ALTER TABLE {runs} ADD COLUMN IF NOT EXISTS replay_epoch BIGINT
                 GENERATED ALWAYS AS ({REPLAY_EPOCH_EXPRESSION}) VIRTUAL"
        )));
        // The version 12 contract of `commit_run` (no `in_body_from`) was never released; an
        // upgraded development database must not keep it beside the new one.
        migrate.push(Arc::from(format!(
            "DROP FUNCTION IF EXISTS {p}commit_run(uuid, bigint, text, jsonb, timestamptz, timestamptz, text, jsonb, boolean, uuid, uuid, int[], jsonb[], text[])"
        )));
        let migrate_functions: Vec<Arc<str>> = vec![
            Arc::from(sched_at_function(p)),
            Arc::from(claim_due_function(p, &runs)),
            Arc::from(journal_put_function(p, &runs, &journal)),
            Arc::from(commit_run_function(p, &runs, &body, &run_blob)),
        ];
        migrate.extend(migrate_functions);
        migrate.extend(functions::run_store_functions(p).into_iter().map(Arc::from));
        // Schema version 10 (ADR 0081's L2): the memory lesson table, in every migration whatever
        // the `memory` feature says (see [`memory_lesson_ddl`]), before the version row. A fresh
        // database and an upgrade end with the same tables.
        migrate.extend(memory_lesson_ddl(p));
        // Record the version, and raise it from an older one. Never lower it: a process
        // running an older release must not undo a newer one's migration.
        migrate.push(Arc::from(format!(
            "INSERT INTO {meta} (key, value) VALUES ('schema_version', '{SCHEMA_VERSION}')
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value
              WHERE {meta}.value::INT < EXCLUDED.value::INT"
        )));
        Self {
            migrate,
            migrate_blobs,
            migrate_body,
            meta_table: meta.clone(),
            runs_table: runs.clone(),
            migrate_lock: migrate_lock_key(p),
            listing_index: runs_list.clone(),
            // `to_regclass` resolves the unqualified name through the search path, like every
            // other statement here, so two deployments that share a database with the same prefix
            // in different schemas each inspect their own index (a `pg_class.relname` match would
            // read whichever came first).
            listing_index_state: Arc::from(
                "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass($1)",
            ),
            create_listing_index: Arc::from(format!(
                "CREATE INDEX CONCURRENTLY IF NOT EXISTS {runs_list}
                 ON {runs} (agent, (conversation_id COLLATE \"C\"), updated_at DESC, id DESC)
                 INCLUDE (status)
                 WHERE conversation_id IS NOT NULL"
            )),
            drop_listing_index: Arc::from(format!("DROP INDEX CONCURRENTLY IF EXISTS {runs_list}")),
            drop_v3_listing_index: Arc::from(format!(
                "DROP INDEX CONCURRENTLY IF EXISTS {runs_list_v3}"
            )),
            schema_version: Arc::from(format!(
                "SELECT value FROM {meta} WHERE key = 'schema_version'"
            )),
            // Every store operation is one call of a database function (ADR 0094, decision 1;
            // the functions are `functions.rs` and, for the four of ADR 0082, this file). The
            // statement names the columns the Rust side decodes and nothing else.
            insert_run: Arc::from(format!(
                "SELECT {RUN_METADATA_COLUMNS} FROM {p}create_run($1, $2, $3, $4, $5, $6, $7, $8)"
            )),
            load_run: Arc::from(format!(
                "SELECT {} FROM {p}load_run($1)",
                served_columns("")
            )),
            // The observer's read: the same document as `load_run`, its own function so a later
            // release can make the observer cheaper than the worker. Never a body row.
            load_head: Arc::from(format!(
                "SELECT {} FROM {p}load_head($1)",
                served_columns("")
            )),
            run_header: Arc::from(format!(
                "SELECT {RUN_HEADER_COLUMNS} FROM {p}run_header($1)"
            )),
            body_list: Arc::from(format!("SELECT idx, message FROM {p}body_list($1, $2)")),
            gc_body: Arc::from(format!("SELECT {p}gc_body($1, $2, $3)")),
            open_run: Arc::from(format!(
                "SELECT {} FROM {p}open_run($1, $2)",
                served_columns("")
            )),
            journal_get: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at FROM {p}journal_get($1, $2)"
            )),
            // The append is a function (schema version 12, slice P4): the insert, the winner's
            // read and the non-determinism check are one call.
            journal_put: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at
                   FROM {p}journal_put($1, $2, $3, $4, $5, $6, $7)"
            )),
            // The commit is a function (schema version 12, slices P3 and P5, and K1): the version
            // compare, the body plan and write, the blob references, the update and the
            // collection of superseded generations are one call.
            commit_run: Arc::from(format!(
                "SELECT outcome, actual, {RUN_METADATA_COLUMNS}
                   FROM {p}commit_run($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)"
            )),
            journal_list: Arc::from(format!(
                "SELECT seq, name, ok, payload, signature, recorded_at FROM {p}journal_list($1)"
            )),
            claim_due: Arc::from(format!(
                "SELECT {} FROM {p}claim_due($1, $2, $3, $4, $5, $6, $7)",
                served_columns("")
            )),
            renew_lease: Arc::from(format!("SELECT {p}renew_lease($1, $2, $3, $4) AS renewed")),
            release_lease: Arc::from(format!("SELECT {p}release_lease($1, $2)")),
            lease_until: Arc::from(format!("SELECT {p}lease_until($1) AS lease_until")),
            // One statement (the budget of `activity` is 1, ADR 0095 T4, and one statement reads one
            // snapshot): the single row of `activity` joined to the epoch rows, which are none when no
            // run is open, so the row of `activity` still comes back once with NULL epoch columns.
            activity: Arc::from(format!(
                "SELECT a.busy, a.next_due_at, e.replay_epoch, e.open_runs
                   FROM {p}activity($2, $1) a
                   LEFT JOIN {p}activity_epochs($2) e ON true
                  ORDER BY e.replay_epoch"
            )),
            purge: Arc::from(format!(
                "SELECT purged_runs, purged_blobs FROM {p}purge_finished($1, $2, $3)"
            )),
            list_prefix: Arc::from(format!(
                "SELECT {} FROM {p}list_runs_prefix($1, $2, $3, $4, $5, $6, $7, $8)",
                served_columns("")
            )),
            list_exact: Arc::from(format!(
                "SELECT {} FROM {p}list_runs_exact($1, $2, $3, $4, $5, $6, $7)",
                served_columns("")
            )),
            count_prefix: Arc::from(format!(
                "SELECT {p}count_runs_prefix($1, $2, $3, $4, $5) AS count"
            )),
            count_exact: Arc::from(format!(
                "SELECT {p}count_runs_exact($1, $2, $3, $4) AS count"
            )),
            push_put: Arc::from(format!(
                "SELECT {PUSH_COLUMNS} FROM {p}push_put($1, $2, $3, $4, $5, $6, $7)"
            )),
            push_list: Arc::from(format!("SELECT {PUSH_COLUMNS} FROM {p}push_list($1)")),
            push_delete: Arc::from(format!("SELECT {p}push_delete($1, $2) AS deleted")),
            push_claim: Arc::from(format!(
                "SELECT {PUSH_COLUMNS} FROM {p}push_claim_due($1, $2, $3, $4, $5)"
            )),
            push_commit: Arc::from(format!(
                "SELECT outcome, actual, {PUSH_COLUMNS} FROM {p}push_commit($1, $2, $3, $4, $5, $6, $7, $8, $9)"
            )),
            put_blob: Arc::from(format!("SELECT {p}put_blob($1, $2, $3)")),
            get_blob: Arc::from(format!("SELECT {p}get_blob($1) AS bytes")),
            blob_exists: Arc::from(format!("SELECT {p}blob_stored($1) AS exists")),
            purge_blobs: Arc::from(format!("SELECT {p}purge_blobs($1, $2) AS purged")),
            runs_pkey,
            open_conversation_index,
        }
    }
}

/// The claim function (schema version 9, ADR 0082 slice P2): `<prefix>claim_due(agents, worker,
/// pinned, busy, now, until, max)`. It picks the runs of `agents` that are due (`sched_at <= now`),
/// not in `busy` (the runs the caller is stepping) and whose lease is free or ended, in claim order
/// (`sched_at`, `id`), at most `max`, locks them with `FOR UPDATE SKIP LOCKED` so a claim never
/// waits for a row another worker holds, sets the lease (`lease_owner = worker`,
/// `lease_until = until`) and returns the claimed runs in that order, each as the record a reader
/// is served (the `served` column). With `pinned`, only a run no worker owns or the worker owns is
/// a candidate, or one whose owner's lease ran out (a released run has none, so it stays with its
/// owner; schema version 16), and the claim ties it to the worker; without it the owner is
/// neither read nor written.
///
/// Both times are arguments (decision 2): the database's clock is never read. A SQL-standard body
/// (`BEGIN ATOMIC`) is parsed and bound when the function is created, so a renamed column fails
/// the migration, not a claim. The one statement is a data-modifying `WITH` whose rows are then
/// ordered: the order of an `UPDATE .. RETURNING` is unspecified.
pub(super) fn claim_due_function(p: &str, runs: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}claim_due(
             in_agents text[], in_worker text, in_pinned boolean, in_busy uuid[],
             in_now timestamptz, in_until timestamptz, in_limit bigint)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text,
                        served jsonb, wake_at timestamptz, version bigint,
                        created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql
         BEGIN ATOMIC
             WITH due AS (
                 SELECT d.id FROM {runs} d
                  WHERE d.agent = ANY(in_agents)
                    AND d.id <> ALL(in_busy)
                    AND d.sched_at <= in_now
                    AND (d.lease_until IS NULL OR d.lease_until <= in_now)
                    AND (NOT in_pinned OR d.owner IS NULL OR d.owner = in_worker
                         OR d.lease_until IS NOT NULL)
                  ORDER BY d.sched_at, d.id
                  LIMIT in_limit
                  FOR NO KEY UPDATE SKIP LOCKED
             ), claimed AS (
                 UPDATE {runs} r
                    SET lease_owner = in_worker, lease_until = in_until,
                        owner = CASE WHEN in_pinned THEN in_worker ELSE r.owner END
                   FROM due
                  WHERE r.id = due.id
                 RETURNING r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.served,
                           r.wake_at, r.version, r.created_at, r.updated_at, r.sched_at
             )
             SELECT c.id, c.agent, c.conversation_id, c.parent_id, c.status, c.served,
                    c.wake_at, c.version, c.created_at, c.updated_at
               FROM claimed c
              ORDER BY c.sched_at, c.id;
         END"
    )
}

/// `<prefix>sched_at(status, wake_at, updated_at)` (schema version 12, ADR 0082 slice P3): when a
/// run is due, the rule of `adam_core::store::sched_at`: runnable at its wake time or, with none,
/// its last update; parked at its wake time; done and failed never. `IMMUTABLE`: a pure function
/// of its arguments, so the create statement and the commit function share one rule.
pub(super) fn sched_at_function(p: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}sched_at(
             in_status text, in_wake_at timestamptz, in_updated_at timestamptz)
         RETURNS timestamptz
         LANGUAGE sql IMMUTABLE
         RETURN CASE in_status
                    WHEN 'runnable' THEN COALESCE(in_wake_at, in_updated_at)
                    WHEN 'parked' THEN in_wake_at
                    ELSE NULL
                END"
    )
}

/// `<prefix>journal_put(run, seq, name, ok, payload, signature, recorded_at)` (schema version 12,
/// ADR 0082 slice P4): record a step once. The first writer of `(run, seq)` wins; a later one
/// receives the winner's row, and a different step name is `AD002` (non-determinism) with the
/// recorded name as the error's `DETAIL`. PL/pgSQL, `VOLATILE`: the winner is read by a second
/// statement, which takes a fresh snapshot, so a write another transaction has just committed is
/// seen. A missing run is the foreign key's `23503`, which the caller maps to `NotFound`. The
/// signature is stored byte for byte (ADR 0068).
pub(super) fn journal_put_function(p: &str, runs: &str, journal: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}journal_put(
             in_run uuid, in_seq bigint, in_name text, in_ok boolean, in_payload jsonb,
             in_signature text, in_recorded_at timestamptz)
         RETURNS TABLE (seq bigint, name text, ok boolean, payload jsonb, signature text,
                        recorded_at timestamptz)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         BEGIN
             -- The run row first, in the weakest mode that keeps the run from being deleted under
             -- the append (what the foreign key takes anyway): it conflicts with neither a commit's
             -- `FOR NO KEY UPDATE` nor another append. A missing run falls through to the foreign
             -- key's `23503`.
             PERFORM 1 FROM {runs} r WHERE r.id = in_run FOR KEY SHARE;
             INSERT INTO {journal} AS j (run_id, seq, name, ok, payload, signature, recorded_at)
             VALUES (in_run, in_seq, in_name, in_ok, in_payload, in_signature, in_recorded_at)
             ON CONFLICT (run_id, seq) DO NOTHING
             RETURNING j.seq, j.name, j.ok, j.payload, j.signature, j.recorded_at
             INTO seq, name, ok, payload, signature, recorded_at;
             IF FOUND THEN
                 RETURN NEXT;
                 RETURN;
             END IF;
             -- Someone else recorded this step first: theirs is the truth.
             SELECT j.seq, j.name, j.ok, j.payload, j.signature, j.recorded_at
               INTO seq, name, ok, payload, signature, recorded_at
               FROM {journal} j WHERE j.run_id = in_run AND j.seq = in_seq;
             IF NOT FOUND THEN
                 RAISE EXCEPTION 'journal entry %/% vanished', in_run, in_seq
                       USING ERRCODE = 'AD003';
             END IF;
             IF name <> in_name THEN
                 RAISE EXCEPTION 'the journal of run % holds another step at %', in_run, in_seq
                       USING ERRCODE = 'AD002', DETAIL = name;
             END IF;
             RETURN NEXT;
         END
         $fn$"
    )
}

/// `<prefix>commit_run(..)` (schema version 12, ADR 0082 slices P3 and P5, and ADR 0094 K1): one
/// commit, one call. It locks the run row (`FOR NO KEY UPDATE`: the commit changes no key column,
/// so a journal or body insert's foreign-key check is not blocked), then:
///
/// * the run is missing: outcome `missing`; its version is not `in_expected`: outcome `conflict`
///   with the version that won (`actual`), or, when `in_write_key` equals the key of the run's last
///   commit and the version is `in_expected + 1`, outcome `replayed` with the recorded record and
///   nothing written (K1: the retry of a commit that landed). A lost race is an answer, not an
///   error, and is reported before anything is written;
/// * with a body (`in_has_body`): the rows' indexes must be their positions and the append must not
///   start past the rows (`AD001`); the generation is the caller's, else the current head's when
///   the head is current, else a new one; only the rows after the head's `len` are written (a new
///   generation writes all). The caller sends only the rows from `in_body_from` (its hint of that
///   `len`, `0` to send all): a start below the hint is the outcome `need_rows` with the start in
///   `actual`, nothing written, and the caller sends again from there; a row another attempt left at a slot is adopted when it holds the same
///   message (`jsonb` equality), collected once when it is older than five minutes, and a fresh
///   different one is `AD004` (the rows written so far roll back with the statement); a slot still
///   occupied after a collection is `AD003`; the head's `body` is patched to `{generation, len}`
///   (`AD001` when the head has none);
/// * blob references are added once per digest;
/// * the run is updated (`sched_at` by the `sched_at` function; the head and its version only when
///   a head is given; the write key always), and a commit with a body then collects the
///   generations it superseded after one hour, best effort (a failure there never fails the
///   commit).
///
/// `jsonb` arguments: a head or state is bound as the caller's `storable` value, an absent head is
/// SQL `NULL`. Every time is the caller's (`in_now`). A unique violation of the open-conversation
/// index (a status change that opens a second run of a conversation) is raised as the server
/// raises it, and the caller maps it.
pub(super) fn commit_run_function(p: &str, runs: &str, body: &str, run_blob: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {p}commit_run(
             in_id uuid, in_expected bigint, in_status text, in_state jsonb,
             in_wake_at timestamptz, in_now timestamptz, in_write_key text, in_head jsonb,
             in_has_body boolean, in_body_generation uuid, in_writer uuid,
             in_body_from int, in_body_idx int[], in_body_messages jsonb[], in_blobs text[])
         RETURNS TABLE (outcome text, actual bigint, id uuid, agent text, conversation_id text,
                        parent_id uuid, status text, wake_at timestamptz, version bigint,
                        created_at timestamptz, updated_at timestamptz)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         DECLARE
             v_version bigint;
             v_cur_head jsonb;
             v_head_version bigint;
             v_last_key text;
             v_head jsonb := in_head;
             v_gen uuid;
             v_cur_gen uuid;
             v_cur_len bigint;
             v_start bigint;
             v_n int;
             v_pass int;
             v_live bigint;
             v_orphans int[];
             v_bad_pos bigint;
             v_bad_idx int;
         BEGIN
             SELECT r.version, CASE WHEN in_has_body THEN r.head END, r.head_version, r.last_write_key
               INTO v_version, v_cur_head, v_head_version, v_last_key
               FROM {runs} r WHERE r.id = in_id FOR NO KEY UPDATE;
             IF NOT FOUND THEN
                 outcome := 'missing';
                 RETURN NEXT;
                 RETURN;
             END IF;
             IF v_version <> in_expected THEN
                 IF in_write_key IS NOT NULL AND v_version = in_expected + 1
                    AND v_last_key = in_write_key THEN
                     outcome := 'replayed';
                     SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.wake_at,
                            r.version, r.created_at, r.updated_at
                       INTO id, agent, conversation_id, parent_id, status, wake_at, version,
                            created_at, updated_at
                       FROM {runs} r WHERE r.id = in_id;
                     RETURN NEXT;
                     RETURN;
                 END IF;
                 outcome := 'conflict';
                 actual := v_version;
                 RETURN NEXT;
                 RETURN;
             END IF;

             IF in_has_body THEN
                 v_n := COALESCE(in_body_from, 0) + COALESCE(cardinality(in_body_idx), 0);
                 SELECT COALESCE(in_body_from, 0) + t.pos - 1, t.idx INTO v_bad_pos, v_bad_idx
                   FROM unnest(in_body_idx) WITH ORDINALITY AS t(idx, pos)
                  WHERE t.idx <> COALESCE(in_body_from, 0) + t.pos - 1 ORDER BY t.pos LIMIT 1;
                 IF FOUND THEN
                     RAISE EXCEPTION 'body row % has index %', v_bad_pos, v_bad_idx
                           USING ERRCODE = 'AD001';
                 END IF;
                 -- The generation the current head names, when that head is current.
                 IF v_head_version = in_expected AND jsonb_typeof(v_cur_head -> 'body') = 'object'
                    AND (v_cur_head #>> '{{body,generation}}') ~* '^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$'
                    AND jsonb_typeof(v_cur_head #> '{{body,len}}') = 'number'
                    AND (v_cur_head #>> '{{body,len}}') ~ '^[0-9]{{1,18}}$' THEN
                     v_cur_gen := (v_cur_head #>> '{{body,generation}}')::uuid;
                     v_cur_len := (v_cur_head #>> '{{body,len}}')::bigint;
                 END IF;
                 v_gen := COALESCE(in_body_generation, v_cur_gen, gen_random_uuid());
                 v_start := CASE WHEN in_body_generation IS NOT NULL OR v_cur_gen IS NULL
                                 THEN 0 ELSE v_cur_len END;
                 IF v_start > v_n THEN
                     RAISE EXCEPTION 'the body append starts at %, past the % rows given',
                           v_start, v_n USING ERRCODE = 'AD001';
                 END IF;
                 IF v_start < COALESCE(in_body_from, 0) THEN
                     -- The caller sent rows from its hint and the run needs earlier ones: nothing
                     -- is written, and `actual` names the first row the caller must send.
                     outcome := 'need_rows';
                     actual := v_start;
                     RETURN NEXT;
                     RETURN;
                 END IF;
                 IF v_head IS NOT NULL THEN
                     IF jsonb_typeof(v_head -> 'body') IS DISTINCT FROM 'object' THEN
                         RAISE EXCEPTION 'a v5 head must carry a body object'
                               USING ERRCODE = 'AD001';
                     END IF;
                     v_head := jsonb_set(
                         jsonb_set(v_head, '{{body,generation}}', to_jsonb(v_gen::text)),
                         '{{body,len}}', to_jsonb(v_n));
                 END IF;
                 IF v_start < v_n THEN
                     FOR v_pass IN 0..1 LOOP
                         INSERT INTO {body} (run_id, generation, idx, message, writer, written_at)
                         SELECT in_id, v_gen, t.idx, t.msg, in_writer, in_now
                           FROM unnest(in_body_idx, in_body_messages) AS t(idx, msg)
                          WHERE t.idx >= v_start
                         ON CONFLICT (run_id, generation, idx) DO NOTHING;
                         SELECT count(*) FILTER (WHERE b.message <> e.msg
                                                   AND b.written_at >= in_now - interval '5 minutes'),
                                array_agg(b.idx) FILTER (WHERE b.message <> e.msg
                                                   AND b.written_at < in_now - interval '5 minutes')
                           INTO v_live, v_orphans
                           FROM {body} b
                           JOIN unnest(in_body_idx, in_body_messages) AS e(idx, msg) ON e.idx = b.idx
                          WHERE b.run_id = in_id AND b.generation = v_gen
                            AND b.idx >= v_start AND b.writer <> in_writer;
                         IF v_live > 0 THEN
                             RAISE EXCEPTION 'a live attempt wrote a different body row of run %',
                                   in_id USING ERRCODE = 'AD004';
                         END IF;
                         EXIT WHEN v_orphans IS NULL;
                         IF v_pass = 1 THEN
                             RAISE EXCEPTION 'body generation % of run %: a collected slot is still occupied',
                                   v_gen, in_id USING ERRCODE = 'AD003';
                         END IF;
                         DELETE FROM {body}
                          WHERE run_id = in_id AND generation = v_gen
                            AND idx = ANY(v_orphans) AND writer <> in_writer;
                     END LOOP;
                 END IF;
             END IF;

             IF cardinality(in_blobs) > 0 THEN
                 INSERT INTO {run_blob} (run_id, digest)
                 SELECT DISTINCT in_id, d FROM unnest(in_blobs) AS d
                 ON CONFLICT (run_id, digest) DO NOTHING;
             END IF;

             UPDATE {runs} r
                SET status = in_status, state = in_state, wake_at = in_wake_at,
                    sched_at = {p}sched_at(in_status, in_wake_at, in_now),
                    version = r.version + 1, updated_at = in_now, last_write_key = in_write_key,
                    head = CASE WHEN v_head IS NULL THEN r.head ELSE v_head END,
                    head_version = CASE WHEN v_head IS NULL THEN r.head_version
                                        ELSE in_expected + 1 END
              WHERE r.id = in_id AND r.version = in_expected
          RETURNING r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.wake_at, r.version,
                    r.created_at, r.updated_at
               INTO id, agent, conversation_id, parent_id, status, wake_at, version, created_at,
                    updated_at;
             IF NOT FOUND THEN
                 -- The lock above makes this unreachable; if it ever is reached, the error rolls
                 -- back the body rows and blob references this call wrote, which a quiet
                 -- `conflict` answer would keep.
                 RAISE EXCEPTION 'run % moved under its own lock', in_id USING ERRCODE = 'AD003';
             END IF;

             IF in_has_body THEN
                 -- Superseded generations go after the update: a commit that lost named nothing.
                 -- Best effort: a failure here never fails the commit.
                 BEGIN
                     DELETE FROM {body}
                      WHERE run_id = in_id AND generation <> v_gen
                        AND written_at < in_now - interval '1 hour';
                 EXCEPTION WHEN OTHERS THEN
                     NULL;
                 END;
             END IF;
             outcome := 'ok';
             RETURN NEXT;
         END
         $fn$"
    )
}
