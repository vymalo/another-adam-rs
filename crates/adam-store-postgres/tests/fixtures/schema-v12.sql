-- The schema version 12 that adam-store-postgres emits.
-- Regenerate with ADAM_WRITE_FIXTURE=1 cargo test -p adam-store-postgres --lib the_statements_equal_the_version_12_fixture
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
                    AND (NOT in_pinned OR d.owner IS NULL OR d.owner = in_worker)
                  ORDER BY d.sched_at, d.id
                  LIMIT in_limit
                  FOR UPDATE SKIP LOCKED
             ), claimed AS (
                 UPDATE adam_runs r
                    SET lease_owner = in_worker, lease_until = in_until,
                        owner = CASE WHEN in_pinned THEN COALESCE(r.owner, in_worker) ELSE r.owner END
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
             in_body_idx int[], in_body_messages jsonb[], in_blobs text[])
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
                 v_n := COALESCE(cardinality(in_body_idx), 0);
                 SELECT t.pos - 1, t.idx INTO v_bad_pos, v_bad_idx
                   FROM unnest(in_body_idx) WITH ORDINALITY AS t(idx, pos)
                  WHERE t.idx <> t.pos - 1 ORDER BY t.pos LIMIT 1;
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

INSERT INTO adam_meta (key, value) VALUES ('schema_version', '12')
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value
              WHERE adam_meta.value::INT < EXCLUDED.value::INT;
