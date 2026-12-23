-- The schema version 17 that adam-store-postgres emits.
-- Regenerate with ADAM_WRITE_FIXTURE=1 cargo test -p adam-store-postgres --lib the_statements_equal_the_version_17_fixture
CREATE TABLE IF NOT EXISTS adam_meta (
                    key   TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );

CREATE TABLE IF NOT EXISTS adam_runs (
                    id              UUID        NOT NULL,
                    agent           TEXT        NOT NULL,
                    conversation_id TEXT,
                    parent_id       UUID,
                    status          TEXT        NOT NULL CHECK (status IN ('runnable', 'parked', 'done', 'failed')),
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
                    CONSTRAINT adam_runs_pkey PRIMARY KEY (id)
                );

CREATE TABLE IF NOT EXISTS adam_push (
                    run_id          UUID        NOT NULL REFERENCES adam_runs (id) ON DELETE CASCADE,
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
                );

CREATE INDEX IF NOT EXISTS adam_push_due ON adam_push (agent, next_attempt_at, run_id, id)
                 WHERE state = 'active';

ALTER TABLE adam_runs ADD COLUMN IF NOT EXISTS owner TEXT;

CREATE INDEX IF NOT EXISTS adam_runs_due ON adam_runs (agent, sched_at, id)
                 WHERE sched_at IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS adam_runs_open_conversation
                 ON adam_runs (agent, conversation_id)
                 WHERE conversation_id IS NOT NULL AND status IN ('runnable', 'parked');

CREATE INDEX IF NOT EXISTS adam_runs_finished ON adam_runs (agent, updated_at)
                 WHERE status IN ('done', 'failed');

CREATE INDEX IF NOT EXISTS adam_runs_parent ON adam_runs (parent_id) WHERE parent_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS adam_runs_list_status
                 ON adam_runs (agent, (conversation_id COLLATE "C"), updated_at DESC, id DESC)
                 INCLUDE (status)
                 WHERE conversation_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS adam_journal (
                    run_id      UUID        NOT NULL REFERENCES adam_runs (id) ON DELETE CASCADE,
                    seq         BIGINT      NOT NULL CHECK (seq >= 0),
                    name        TEXT        NOT NULL,
                    ok          BOOLEAN     NOT NULL,
                    payload     JSONB       NOT NULL,
                    recorded_at TIMESTAMPTZ NOT NULL,
                    signature   TEXT,
                    PRIMARY KEY (run_id, seq)
                );

ALTER TABLE adam_journal ADD COLUMN IF NOT EXISTS signature TEXT;

CREATE TABLE IF NOT EXISTS adam_blob (
                    digest      TEXT        NOT NULL CHECK (digest ~ '^[0-9a-f]{64}$'),
                    bytes       BYTEA       NOT NULL,
                    size        BIGINT      NOT NULL CHECK (size = octet_length(bytes)),
                    created_at  TIMESTAMPTZ NOT NULL,
                    CONSTRAINT adam_blob_pkey PRIMARY KEY (digest)
                );

CREATE INDEX IF NOT EXISTS adam_blob_gc ON adam_blob (created_at);

CREATE TABLE IF NOT EXISTS adam_run_blob (
                    run_id  UUID NOT NULL REFERENCES adam_runs (id) ON DELETE CASCADE,
                    digest  TEXT NOT NULL,
                    CONSTRAINT adam_run_blob_pkey PRIMARY KEY (run_id, digest)
                );

CREATE INDEX IF NOT EXISTS adam_run_blob_digest ON adam_run_blob (digest);

ALTER TABLE adam_runs ADD COLUMN IF NOT EXISTS head JSONB;

ALTER TABLE adam_runs ADD COLUMN IF NOT EXISTS head_version BIGINT;

CREATE TABLE IF NOT EXISTS adam_body (
                    run_id      UUID        NOT NULL REFERENCES adam_runs (id) ON DELETE CASCADE,
                    generation  UUID        NOT NULL,
                    idx         INTEGER     NOT NULL CHECK (idx >= 0),
                    message     JSONB       NOT NULL,
                    writer      UUID        NOT NULL,
                    written_at  TIMESTAMPTZ NOT NULL,
                    PRIMARY KEY (run_id, generation, idx)
                );

CREATE INDEX IF NOT EXISTS adam_body_written ON adam_body (written_at);

ALTER TABLE adam_runs ADD COLUMN IF NOT EXISTS served JSONB
                 GENERATED ALWAYS AS (CASE WHEN jsonb_typeof(head) = 'object' AND (head_version = version OR state = 'null'::jsonb) THEN head ELSE state END) VIRTUAL;

ALTER TABLE adam_runs ADD COLUMN IF NOT EXISTS last_write_key TEXT;

ALTER TABLE adam_runs ADD COLUMN IF NOT EXISTS replay_epoch BIGINT
                 GENERATED ALWAYS AS (COALESCE(CASE WHEN jsonb_typeof(head -> 'epoch') = 'number' THEN CASE WHEN (head -> 'epoch')::numeric BETWEEN 0 AND 4294967295 AND (head -> 'epoch')::numeric = trunc((head -> 'epoch')::numeric) THEN (head -> 'epoch')::numeric::bigint END END, CASE WHEN jsonb_typeof(state -> 'epoch') = 'number' THEN CASE WHEN (state -> 'epoch')::numeric BETWEEN 0 AND 4294967295 AND (state -> 'epoch')::numeric = trunc((state -> 'epoch')::numeric) THEN (state -> 'epoch')::numeric::bigint END END, 0)) VIRTUAL;

DROP FUNCTION IF EXISTS adam_commit_run(uuid, bigint, text, jsonb, timestamptz, timestamptz, text, jsonb, boolean, uuid, uuid, int[], jsonb[], text[]);

CREATE OR REPLACE FUNCTION adam_sched_at(
             in_status text, in_wake_at timestamptz, in_updated_at timestamptz)
         RETURNS timestamptz
         LANGUAGE sql IMMUTABLE
         RETURN CASE in_status
                    WHEN 'runnable' THEN COALESCE(in_wake_at, in_updated_at)
                    WHEN 'parked' THEN in_wake_at
                    ELSE NULL
                END;

CREATE OR REPLACE FUNCTION adam_claim_due(
             in_agents text[], in_worker text, in_pinned boolean, in_busy uuid[],
             in_now timestamptz, in_until timestamptz, in_limit bigint)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text,
                        served jsonb, wake_at timestamptz, version bigint,
                        created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql
         BEGIN ATOMIC
             WITH due AS (
                 SELECT d.id FROM adam_runs d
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
                 UPDATE adam_runs r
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
         END;

CREATE OR REPLACE FUNCTION adam_journal_put(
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
             PERFORM 1 FROM adam_runs r WHERE r.id = in_run FOR KEY SHARE;
             INSERT INTO adam_journal AS j (run_id, seq, name, ok, payload, signature, recorded_at)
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
               FROM adam_journal j WHERE j.run_id = in_run AND j.seq = in_seq;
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
         $fn$;

CREATE OR REPLACE FUNCTION adam_commit_run(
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
               FROM adam_runs r WHERE r.id = in_id FOR NO KEY UPDATE;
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
                       FROM adam_runs r WHERE r.id = in_id;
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
                    AND (v_cur_head #>> '{body,generation}') ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
                    AND jsonb_typeof(v_cur_head #> '{body,len}') = 'number'
                    AND (v_cur_head #>> '{body,len}') ~ '^[0-9]{1,18}$' THEN
                     v_cur_gen := (v_cur_head #>> '{body,generation}')::uuid;
                     v_cur_len := (v_cur_head #>> '{body,len}')::bigint;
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
                         jsonb_set(v_head, '{body,generation}', to_jsonb(v_gen::text)),
                         '{body,len}', to_jsonb(v_n));
                 END IF;
                 IF v_start < v_n THEN
                     FOR v_pass IN 0..1 LOOP
                         INSERT INTO adam_body (run_id, generation, idx, message, writer, written_at)
                         SELECT in_id, v_gen, t.idx, t.msg, in_writer, in_now
                           FROM unnest(in_body_idx, in_body_messages) AS t(idx, msg)
                          WHERE t.idx >= v_start
                         ON CONFLICT (run_id, generation, idx) DO NOTHING;
                         SELECT count(*) FILTER (WHERE b.message <> e.msg
                                                   AND b.written_at >= in_now - interval '5 minutes'),
                                array_agg(b.idx) FILTER (WHERE b.message <> e.msg
                                                   AND b.written_at < in_now - interval '5 minutes')
                           INTO v_live, v_orphans
                           FROM adam_body b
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
                         DELETE FROM adam_body
                          WHERE run_id = in_id AND generation = v_gen
                            AND idx = ANY(v_orphans) AND writer <> in_writer;
                     END LOOP;
                 END IF;
             END IF;

             IF cardinality(in_blobs) > 0 THEN
                 INSERT INTO adam_run_blob (run_id, digest)
                 SELECT DISTINCT in_id, d FROM unnest(in_blobs) AS d
                 ON CONFLICT (run_id, digest) DO NOTHING;
             END IF;

             UPDATE adam_runs r
                SET status = in_status, state = in_state, wake_at = in_wake_at,
                    sched_at = adam_sched_at(in_status, in_wake_at, in_now),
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
                     DELETE FROM adam_body
                      WHERE run_id = in_id AND generation <> v_gen
                        AND written_at < in_now - interval '1 hour';
                 EXCEPTION WHEN OTHERS THEN
                     NULL;
                 END;
             END IF;
             outcome := 'ok';
             RETURN NEXT;
         END
         $fn$;

CREATE OR REPLACE FUNCTION adam_load_run(in_id uuid)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text, served jsonb, wake_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.served, r.wake_at, r.version, r.created_at, r.updated_at FROM adam_runs r WHERE r.id = in_id;
         END;

CREATE OR REPLACE FUNCTION adam_load_head(in_id uuid)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text, served jsonb, wake_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.served, r.wake_at, r.version, r.created_at, r.updated_at FROM adam_runs r WHERE r.id = in_id;
         END;

CREATE OR REPLACE FUNCTION adam_run_header(in_id uuid)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text, wake_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz, lease_until timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.wake_at, r.version,
                    r.created_at, r.updated_at, r.lease_until
               FROM adam_runs r WHERE r.id = in_id;
         END;

CREATE OR REPLACE FUNCTION adam_open_run(in_agent text, in_conversation_id text)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text, served jsonb, wake_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.served, r.wake_at, r.version, r.created_at, r.updated_at FROM adam_runs r
              WHERE r.agent = in_agent AND r.conversation_id = in_conversation_id
                AND r.status IN ('runnable', 'parked');
         END;

CREATE OR REPLACE FUNCTION adam_journal_get(in_run uuid, in_seq bigint)
         RETURNS TABLE (seq bigint, name text, ok boolean, payload jsonb, signature text, recorded_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT j.seq, j.name, j.ok, j.payload, j.signature, j.recorded_at FROM adam_journal j WHERE j.run_id = in_run AND j.seq = in_seq;
         END;

CREATE OR REPLACE FUNCTION adam_journal_list(in_run uuid)
         RETURNS TABLE (seq bigint, name text, ok boolean, payload jsonb, signature text, recorded_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT j.seq, j.name, j.ok, j.payload, j.signature, j.recorded_at FROM adam_journal j WHERE j.run_id = in_run ORDER BY j.seq;
         END;

CREATE OR REPLACE FUNCTION adam_lease_until(in_id uuid)
         RETURNS timestamptz
         LANGUAGE sql STABLE
         RETURN (SELECT r.lease_until FROM adam_runs r WHERE r.id = in_id);

CREATE OR REPLACE FUNCTION adam_activity(in_agents text[], in_now timestamptz)
         RETURNS TABLE (busy bigint, next_due_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT count(*) FILTER (WHERE r.lease_until > in_now),
                    min(r.sched_at) FILTER (WHERE r.lease_until IS NULL OR r.lease_until <= in_now)
               FROM adam_runs r WHERE r.sched_at IS NOT NULL AND r.agent = ANY(in_agents);
         END;

CREATE OR REPLACE FUNCTION adam_activity_epochs(in_agents text[])
         RETURNS TABLE (replay_epoch bigint, open_runs bigint)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.replay_epoch, count(*)
               FROM adam_runs r
              WHERE r.status IN ('runnable', 'parked') AND r.agent = ANY(in_agents)
              GROUP BY r.replay_epoch ORDER BY r.replay_epoch;
         END;

CREATE OR REPLACE FUNCTION adam_activity_by_epoch(in_agents text[], in_now timestamptz)
         RETURNS TABLE (replay_epoch bigint, busy bigint, next_due_at timestamptz, open_runs bigint)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.replay_epoch,
                    count(*) FILTER (WHERE r.sched_at IS NOT NULL AND r.lease_until > in_now),
                    min(r.sched_at) FILTER (WHERE r.lease_until IS NULL OR r.lease_until <= in_now),
                    count(*)
               FROM adam_runs r
              WHERE r.status IN ('runnable', 'parked') AND r.agent = ANY(in_agents)
              GROUP BY r.replay_epoch;
         END;

CREATE OR REPLACE FUNCTION adam_list_runs_prefix(
             in_agent text, in_statuses text[], in_since timestamptz, in_after_at timestamptz,
             in_after_id uuid, in_limit bigint, in_scope text, in_upper text)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text, served jsonb, wake_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.served, r.wake_at, r.version, r.created_at, r.updated_at FROM adam_runs r
              WHERE r.agent = in_agent
                AND r.conversation_id COLLATE "C" >= in_scope AND r.conversation_id COLLATE "C" < in_upper
                AND starts_with(r.conversation_id, in_scope)
                AND (in_statuses IS NULL OR r.status = ANY(in_statuses))
                AND (in_since IS NULL OR r.updated_at >= in_since)
                AND (in_after_at IS NULL OR (r.updated_at, r.id) < (in_after_at, in_after_id))
              ORDER BY r.updated_at DESC, r.id DESC
              LIMIT in_limit;
         END;

CREATE OR REPLACE FUNCTION adam_list_runs_exact(
             in_agent text, in_statuses text[], in_since timestamptz, in_after_at timestamptz,
             in_after_id uuid, in_limit bigint, in_scope text)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text, served jsonb, wake_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.served, r.wake_at, r.version, r.created_at, r.updated_at FROM adam_runs r
              WHERE r.agent = in_agent
                AND r.conversation_id COLLATE "C" = in_scope
                AND (in_statuses IS NULL OR r.status = ANY(in_statuses))
                AND (in_since IS NULL OR r.updated_at >= in_since)
                AND (in_after_at IS NULL OR (r.updated_at, r.id) < (in_after_at, in_after_id))
              ORDER BY r.updated_at DESC, r.id DESC
              LIMIT in_limit;
         END;

CREATE OR REPLACE FUNCTION adam_count_runs_prefix(
             in_agent text, in_statuses text[], in_since timestamptz, in_scope text, in_upper text)
         RETURNS bigint
         LANGUAGE sql STABLE
         RETURN (SELECT count(*) FROM adam_runs r
                  WHERE r.agent = in_agent
                    AND r.conversation_id COLLATE "C" >= in_scope AND r.conversation_id COLLATE "C" < in_upper
                AND starts_with(r.conversation_id, in_scope)
                    AND (in_statuses IS NULL OR r.status = ANY(in_statuses))
                    AND (in_since IS NULL OR r.updated_at >= in_since));

CREATE OR REPLACE FUNCTION adam_count_runs_exact(
             in_agent text, in_statuses text[], in_since timestamptz, in_scope text)
         RETURNS bigint
         LANGUAGE sql STABLE
         RETURN (SELECT count(*) FROM adam_runs r
                  WHERE r.agent = in_agent
                    AND r.conversation_id COLLATE "C" = in_scope
                    AND (in_statuses IS NULL OR r.status = ANY(in_statuses))
                    AND (in_since IS NULL OR r.updated_at >= in_since));

CREATE OR REPLACE FUNCTION adam_body_list(in_run uuid, in_generation uuid)
         RETURNS TABLE (idx integer, message jsonb)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT b.idx, b.message FROM adam_body b
              WHERE b.run_id = in_run AND b.generation = in_generation
              ORDER BY b.idx;
         END;

CREATE OR REPLACE FUNCTION adam_push_list(in_run uuid)
         RETURNS TABLE (run_id uuid, id text, agent text, owner text, config jsonb, cursor jsonb, state text, attempts integer, last_error text, next_attempt_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql STABLE
         BEGIN ATOMIC
             SELECT c.run_id, c.id, c.agent, c.owner, c.config, c.cursor, c.state, c.attempts, c.last_error, c.next_attempt_at, c.version, c.created_at, c.updated_at FROM adam_push c WHERE c.run_id = in_run ORDER BY c.id;
         END;

CREATE OR REPLACE FUNCTION adam_blob_stored(in_digest text)
         RETURNS boolean
         LANGUAGE sql STABLE
         RETURN EXISTS (SELECT 1 FROM adam_blob b WHERE b.digest = in_digest);

CREATE OR REPLACE FUNCTION adam_get_blob(in_digest text)
         RETURNS bytea
         LANGUAGE sql STABLE
         RETURN (SELECT b.bytes FROM adam_blob b WHERE b.digest = in_digest);

CREATE OR REPLACE FUNCTION adam_create_run(
             in_id uuid, in_agent text, in_conversation_id text, in_parent_id uuid,
             in_status text, in_state jsonb, in_wake_at timestamptz, in_now timestamptz)
         RETURNS TABLE (id uuid, agent text, conversation_id text, parent_id uuid, status text, wake_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql
         BEGIN ATOMIC
             INSERT INTO adam_runs AS r (id, agent, conversation_id, parent_id, status, state, wake_at,
                                      sched_at, version, created_at, updated_at)
             VALUES (in_id, in_agent, in_conversation_id, in_parent_id, in_status, in_state,
                     in_wake_at, adam_sched_at(in_status, in_wake_at, in_now), 1, in_now, in_now)
             RETURNING r.id, r.agent, r.conversation_id, r.parent_id, r.status, r.wake_at, r.version, r.created_at, r.updated_at;
         END;

CREATE OR REPLACE FUNCTION adam_renew_lease(
             in_id uuid, in_worker text, in_now timestamptz, in_until timestamptz)
         RETURNS boolean
         LANGUAGE sql
         BEGIN ATOMIC
             WITH renewed AS (
                 UPDATE adam_runs r SET lease_until = in_until
                  WHERE r.id = in_id AND r.lease_owner = in_worker AND r.lease_until > in_now
              RETURNING r.id)
             SELECT EXISTS (SELECT 1 FROM renewed);
         END;

CREATE OR REPLACE FUNCTION adam_release_lease(in_id uuid, in_worker text)
         RETURNS void
         LANGUAGE sql
         BEGIN ATOMIC
             UPDATE adam_runs r SET lease_owner = NULL, lease_until = NULL
              WHERE r.id = in_id AND r.lease_owner = in_worker;
         END;

CREATE OR REPLACE FUNCTION adam_push_put(
             in_run uuid, in_id text, in_agent text, in_owner text, in_config jsonb,
             in_cursor jsonb, in_now timestamptz)
         RETURNS TABLE (run_id uuid, id text, agent text, owner text, config jsonb, cursor jsonb, state text, attempts integer, last_error text, next_attempt_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql
         BEGIN ATOMIC
             INSERT INTO adam_push AS c (run_id, id, agent, owner, config, cursor, state, attempts,
                                      last_error, next_attempt_at, version, created_at, updated_at)
             VALUES (in_run, in_id, in_agent, in_owner, in_config, in_cursor, 'active', 0, NULL,
                     in_now, 1, in_now, in_now)
             ON CONFLICT (run_id, id) DO UPDATE
                SET agent = EXCLUDED.agent, owner = EXCLUDED.owner, config = EXCLUDED.config,
                    cursor = EXCLUDED.cursor, state = 'active', attempts = 0, last_error = NULL,
                    next_attempt_at = EXCLUDED.next_attempt_at, lease_owner = NULL,
                    lease_until = NULL, version = c.version + 1, updated_at = EXCLUDED.updated_at
             RETURNING c.run_id, c.id, c.agent, c.owner, c.config, c.cursor, c.state, c.attempts, c.last_error, c.next_attempt_at, c.version, c.created_at, c.updated_at;
         END;

CREATE OR REPLACE FUNCTION adam_push_delete(in_run uuid, in_id text)
         RETURNS boolean
         LANGUAGE sql
         BEGIN ATOMIC
             WITH gone AS (DELETE FROM adam_push c WHERE c.run_id = in_run AND c.id = in_id
                           RETURNING c.id)
             SELECT EXISTS (SELECT 1 FROM gone);
         END;

CREATE OR REPLACE FUNCTION adam_put_blob(in_digest text, in_bytes bytea, in_now timestamptz)
         RETURNS void
         LANGUAGE sql
         BEGIN ATOMIC
             INSERT INTO adam_blob (digest, bytes, size, created_at)
             VALUES (in_digest, in_bytes, octet_length(in_bytes), in_now)
             ON CONFLICT (digest) DO NOTHING;
         END;

CREATE OR REPLACE FUNCTION adam_push_claim_due(
             in_agents text[], in_now timestamptz, in_limit bigint, in_worker text,
             in_until timestamptz)
         RETURNS TABLE (run_id uuid, id text, agent text, owner text, config jsonb, cursor jsonb, state text, attempts integer, last_error text, next_attempt_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE sql
         BEGIN ATOMIC
             WITH due AS (
                 SELECT d.run_id, d.id FROM adam_push d
                  WHERE d.agent = ANY(in_agents) AND d.state = 'active'
                    AND d.next_attempt_at <= in_now
                    AND (d.lease_until IS NULL OR d.lease_until <= in_now)
                  ORDER BY d.next_attempt_at, d.run_id, d.id
                  LIMIT in_limit
                  FOR NO KEY UPDATE SKIP LOCKED
             ), claimed AS (
                 UPDATE adam_push c SET lease_owner = in_worker, lease_until = in_until
                   FROM due
                  WHERE c.run_id = due.run_id AND c.id = due.id
              RETURNING c.run_id, c.id, c.agent, c.owner, c.config, c.cursor, c.state, c.attempts, c.last_error, c.next_attempt_at, c.version, c.created_at, c.updated_at
             )
             SELECT c.run_id, c.id, c.agent, c.owner, c.config, c.cursor, c.state, c.attempts, c.last_error, c.next_attempt_at, c.version, c.created_at, c.updated_at FROM claimed c ORDER BY c.next_attempt_at, c.run_id, c.id;
         END;

CREATE OR REPLACE FUNCTION adam_push_commit(
             in_run uuid, in_id text, in_expected bigint, in_state text, in_cursor jsonb,
             in_attempts integer, in_last_error text, in_next_attempt_at timestamptz,
             in_now timestamptz)
         RETURNS TABLE (outcome text, actual bigint, run_id uuid, id text, agent text, owner text, config jsonb, cursor jsonb, state text, attempts integer, last_error text, next_attempt_at timestamptz, version bigint, created_at timestamptz, updated_at timestamptz)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         DECLARE
             v_version bigint;
         BEGIN
             SELECT c.version INTO v_version FROM adam_push c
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
             UPDATE adam_push c
                SET state = in_state, cursor = in_cursor, attempts = in_attempts,
                    last_error = in_last_error, next_attempt_at = in_next_attempt_at,
                    version = c.version + 1, updated_at = in_now, lease_owner = NULL,
                    lease_until = NULL
              WHERE c.run_id = in_run AND c.id = in_id AND c.version = in_expected
          RETURNING c.run_id, c.id, c.agent, c.owner, c.config, c.cursor, c.state, c.attempts, c.last_error, c.next_attempt_at, c.version, c.created_at, c.updated_at
               INTO run_id, id, agent, owner, config, cursor, state, attempts, last_error,
                    next_attempt_at, version, created_at, updated_at;
             IF NOT FOUND THEN
                 RAISE EXCEPTION 'push configuration %/% moved under its own lock', in_run, in_id
                       USING ERRCODE = 'AD003';
             END IF;
             outcome := 'ok';
             RETURN NEXT;
         END
         $fn$;

CREATE OR REPLACE FUNCTION adam_purge_finished(
             in_agent text, in_before timestamptz, in_limit bigint)
         RETURNS TABLE (purged_runs bigint, purged_blobs bigint)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         BEGIN
             DELETE FROM adam_runs
              WHERE id IN (SELECT r.id FROM adam_runs r
                            WHERE r.agent = in_agent AND r.status IN ('done', 'failed')
                              AND r.updated_at < in_before
                            LIMIT in_limit
                            FOR UPDATE SKIP LOCKED);
             GET DIAGNOSTICS purged_runs = ROW_COUNT;
             DELETE FROM adam_blob
              WHERE digest IN (SELECT b.digest FROM adam_blob b
                                WHERE b.created_at < in_before
                                  AND NOT EXISTS (SELECT 1 FROM adam_run_blob x WHERE x.digest = b.digest)
                                LIMIT in_limit);
             GET DIAGNOSTICS purged_blobs = ROW_COUNT;
             RETURN NEXT;
         END
         $fn$;

CREATE OR REPLACE FUNCTION adam_purge_blobs(in_before timestamptz, in_limit bigint)
         RETURNS bigint
         LANGUAGE sql
         BEGIN ATOMIC
             WITH gone AS (
                 DELETE FROM adam_blob
                  WHERE digest IN (SELECT b.digest FROM adam_blob b
                                    WHERE b.created_at < in_before
                                      AND NOT EXISTS (SELECT 1 FROM adam_run_blob x
                                                       WHERE x.digest = b.digest)
                                    LIMIT in_limit)
              RETURNING digest)
             SELECT count(*) FROM gone;
         END;

CREATE OR REPLACE FUNCTION adam_gc_body(
             in_run uuid, in_keep uuid, in_before timestamptz)
         RETURNS bigint
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         DECLARE
             v_gone bigint;
         BEGIN
             -- the generation the head names is never collected, whatever `in_keep` is
             IF NOT EXISTS (SELECT 1 FROM adam_body c
                             WHERE c.run_id = in_run AND c.generation <> in_keep
                               AND c.generation::text IS DISTINCT FROM
                                   (SELECT r.head->'body'->>'generation' FROM adam_runs r WHERE r.id = in_run)
                               AND c.written_at < in_before) THEN
                 RETURN 0;
             END IF;
             PERFORM 1 FROM adam_runs r WHERE r.id = in_run FOR NO KEY UPDATE;
             IF NOT FOUND THEN
                 RETURN 0;
             END IF;
             DELETE FROM adam_body b
              WHERE b.run_id = in_run AND b.generation <> in_keep
                AND b.generation::text IS DISTINCT FROM
                    (SELECT r.head->'body'->>'generation' FROM adam_runs r WHERE r.id = in_run)
                AND b.written_at < in_before;
             GET DIAGNOSTICS v_gone = ROW_COUNT;
             RETURN v_gone;
         END
         $fn$;

CREATE TABLE IF NOT EXISTS adam_memory_lesson (
                scope      TEXT        NOT NULL,
                audience   TEXT        NOT NULL,
                root_cause TEXT        NOT NULL COLLATE "C",
                remedy     TEXT        NOT NULL,
                rationale  TEXT        NOT NULL,
                anchors    JSONB       NOT NULL,
                sources    JSONB       NOT NULL,
                review     TEXT        NOT NULL,
                state      TEXT        NOT NULL,
                created    TIMESTAMPTZ NOT NULL,
                updated    TIMESTAMPTZ NOT NULL,
                retired_at TIMESTAMPTZ,
                CONSTRAINT adam_memory_lesson_pkey PRIMARY KEY (scope, audience, root_cause),
                CONSTRAINT adam_memory_lesson_state CHECK (state IN ('proposed', 'active', 'retired'))
            );

CREATE INDEX IF NOT EXISTS adam_memory_lesson_active ON adam_memory_lesson (scope, audience, updated DESC, root_cause)
             WHERE state = 'active';

CREATE OR REPLACE FUNCTION adam_memory_recall(in_scope text, in_audience text)
             RETURNS TABLE (audience text, root_cause text, remedy text, rationale text, anchors jsonb, sources jsonb, review text, state text, created timestamptz, updated timestamptz, retired_at timestamptz)
             LANGUAGE sql STABLE
             BEGIN ATOMIC
                 SELECT l.audience, l.root_cause, l.remedy, l.rationale, l.anchors, l.sources, l.review, l.state, l.created, l.updated, l.retired_at FROM adam_memory_lesson l
                  WHERE l.scope = in_scope AND l.audience = in_audience AND l.state = 'active'
                  ORDER BY l.updated DESC, l.root_cause ASC;
             END;

CREATE OR REPLACE FUNCTION adam_memory_record(
             in_scope text, in_audience text, in_root_cause text, in_remedy text,
             in_rationale text, in_anchors jsonb, in_sources jsonb, in_review text,
             in_state text, in_created timestamptz, in_updated timestamptz, in_limit bigint)
         RETURNS TABLE (outcome text, audience text, root_cause text, remedy text, rationale text, anchors jsonb, sources jsonb, review text, state text, created timestamptz, updated timestamptz, retired_at timestamptz)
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
               FROM adam_memory_lesson l WHERE l.scope = in_scope AND l.audience = in_audience;
             IF v_mine IS DISTINCT FROM 'active' AND v_served >= in_limit THEN
                 outcome := 'full';
                 RETURN NEXT;
                 RETURN;
             END IF;
             INSERT INTO adam_memory_lesson AS l (scope, audience, root_cause, remedy, rationale, anchors, sources,
                                   review, state, created, updated, retired_at)
             VALUES (in_scope, in_audience, in_root_cause, in_remedy, in_rationale, in_anchors,
                     in_sources, in_review, in_state, in_created, in_updated, NULL)
             ON CONFLICT (scope, audience, root_cause) DO UPDATE
                SET remedy = EXCLUDED.remedy, rationale = EXCLUDED.rationale,
                    anchors = EXCLUDED.anchors, sources = EXCLUDED.sources,
                    review = EXCLUDED.review, state = EXCLUDED.state,
                    updated = EXCLUDED.updated, retired_at = NULL, created = l.created
             RETURNING l.audience, l.root_cause, l.remedy, l.rationale, l.anchors, l.sources, l.review, l.state, l.created, l.updated, l.retired_at
                  INTO audience, root_cause, remedy, rationale, anchors, sources, review, state,
                       created, updated, retired_at;
             outcome := 'ok';
             RETURN NEXT;
         END
         $fn$;

CREATE OR REPLACE FUNCTION adam_memory_retire(
             in_scope text, in_audience text, in_root_cause text, in_at timestamptz)
         RETURNS TABLE (audience text, root_cause text, remedy text, rationale text, anchors jsonb, sources jsonb, review text, state text, created timestamptz, updated timestamptz, retired_at timestamptz)
         LANGUAGE plpgsql VOLATILE
         SET search_path FROM CURRENT
         AS $fn$
         #variable_conflict use_column
         BEGIN
             PERFORM pg_advisory_xact_lock(hashtextextended(in_scope || chr(31) || in_audience, 0));
             UPDATE adam_memory_lesson l
                SET state = 'retired', retired_at = COALESCE(l.retired_at, in_at),
                    updated = CASE WHEN l.state = 'retired' THEN l.updated ELSE in_at END
              WHERE l.scope = in_scope AND l.audience = in_audience AND l.root_cause = in_root_cause
          RETURNING l.audience, l.root_cause, l.remedy, l.rationale, l.anchors, l.sources, l.review, l.state, l.created, l.updated, l.retired_at
               INTO audience, root_cause, remedy, rationale, anchors, sources, review, state,
                    created, updated, retired_at;
             IF FOUND THEN
                 RETURN NEXT;
             END IF;
         END
         $fn$;

INSERT INTO adam_meta (key, value) VALUES ('schema_version', '17')
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value
              WHERE adam_meta.value::INT < EXCLUDED.value::INT;
