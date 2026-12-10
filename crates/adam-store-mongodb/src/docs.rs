//! Encoding helpers, the converters between documents and records, and error classification.

use super::*;

pub(super) fn uuid(id: RunId) -> Bson {
    Bson::from(bson::Uuid::from_bytes(id.0.into_bytes()))
}

pub(super) fn date(t: Timestamp) -> Bson {
    // `truncate_ms` floors as chrono's `timestamp_millis` did; jiff's `as_millisecond` would
    // truncate toward zero for a pre-1970 cutoff, one millisecond off the old bytes.
    Bson::DateTime(bson::DateTime::from_millis(truncate_ms(t).as_millisecond()))
}

pub(super) fn opt_date(t: Option<Timestamp>) -> Bson {
    t.map(date).unwrap_or(Bson::Null)
}

/// How many times a refused attempt re-reads the version while a live attempt of another writer has
/// not moved it yet (see `version_after_a_live_conflict`).
pub(super) const LIVE_CONFLICT_READS: usize = 200;

pub(super) fn journal_id(run: RunId, seq: u64) -> String {
    format!("{run}:{seq}")
}

/// The `_id` of one commit attempt's reference to a digest. A run id is 36 characters and a digest
/// 64, so the join is unambiguous; the attempt token (a fresh UUID per commit call) keeps two racing
/// attempts apart, so each removes only its own document. Documents written before this form are
/// `<run>:<digest>`; readers never parse the `_id`.
pub(super) fn run_blob_id(run: RunId, digest: &BlobId, attempt: Uuid) -> String {
    format!("{run}:{digest}:{attempt}")
}

/// A body generation id as BSON.
pub(super) fn generation_uuid(generation: Uuid) -> Bson {
    Bson::from(bson::Uuid::from_bytes(generation.into_bytes()))
}

/// The `_id` of one body row: `(run, generation, idx)`, the generation's identity and the row's
/// position.
pub(super) fn body_id(run: RunId, generation: Uuid, idx: u32) -> String {
    format!("{run}:{generation}:{idx}")
}

/// How long a superseded body generation stays readable before the next commit of its run collects
/// it.
pub(super) const BODY_GC_GRACE: SignedDuration = SignedDuration::from_hours(1);

/// How old a foreign attempt's body row must be before a commit may collect it.
///
/// A row is written just before its attempt's CAS, so the age that separates a live attempt from a
/// dead one is the **insert→CAS gap** (milliseconds): 5 minutes is far longer than that gap, and
/// longer than the runtime's default 30 s lease. A row older than it belongs to an attempt that
/// died between its insert and its CAS; nothing else will collect it, because the head it never
/// wrote does not name it and the run may not be terminal.
pub(super) const BODY_ORPHAN_GRACE: SignedDuration = SignedDuration::from_mins(5);

/// One row as the document `adam_body` holds.
pub(super) fn body_doc(
    run: RunId,
    generation: Uuid,
    writer: Uuid,
    row: &BodyRow,
    written_at: Timestamp,
) -> StoreResult<Document> {
    let idx = i32::try_from(row.idx).map_err(|_| {
        StoreError::InvalidInput(format!("body index {} exceeds i32::MAX", row.idx))
    })?;
    Ok(doc! {
        "_id": body_id(run, generation, row.idx),
        "run_id": uuid(run),
        "generation": generation_uuid(generation),
        "writer": generation_uuid(writer),
        "idx": idx,
        "message": json_to_bson(&storable(&row.message))?,
        "written_at": date(written_at),
    })
}

/// Whether a body insert landed every row: `inserted + duplicate_keys == expected`.
///
/// A duplicate key is a row that is already there (a retry of the same attempt); any other failure
/// means a row is missing, and the commit must abort **before** the CAS so a head never names a
/// generation that is missing a row.
pub(super) fn body_insert_is_complete(inserted: usize, duplicates: usize, expected: usize) -> bool {
    inserted + duplicates == expected
}

/// The `(inserted, duplicates)` of an unordered `insert_many` that failed, from the write errors it
/// reports. `None` when the error is not an `InsertMany` answer, or when the server reported a
/// **write concern** error: the write may or may not have landed, so nothing can be said about what
/// is complete, and the commit must abort before the CAS.
pub(super) fn body_insert_counts(
    err: &mongodb::error::Error,
    expected: usize,
) -> Option<(usize, usize)> {
    let ErrorKind::InsertMany(failure) = err.kind.as_ref() else {
        return None;
    };
    if failure.write_concern_error.is_some() {
        return None;
    }
    let errors = failure.write_errors.as_ref()?;
    let duplicates = errors
        .iter()
        .filter(|write| write.code == DUPLICATE_KEY)
        .count();
    Some((expected.saturating_sub(errors.len()), duplicates))
}
/// The transcript rows one commit writes, resolved before the CAS: the generation, where the
/// append starts, this attempt's writer, the full transcript and the write time.
pub(super) struct BodyPlan {
    pub(super) generation: Uuid,
    pub(super) start: usize,
    pub(super) writer: Uuid,
    pub(super) rows: Vec<BodyRow>,
    pub(super) written_at: Timestamp,
}

/// Whether a stored foreign row is the row this attempt would write at the same index: the
/// message after the same [`storable`] normalization [`body_doc`] applied, never the raw bytes.
pub(super) fn foreign_row_matches(stored: &Document, rows: &[BodyRow]) -> bool {
    let Ok(idx) = get_u64(stored, "idx") else {
        return false;
    };
    let Ok(idx) = usize::try_from(idx) else {
        return false;
    };
    let Some(expected) = rows.get(idx) else {
        return false;
    };
    let expected = storable(&expected.message);
    stored
        .get("message")
        .and_then(|message| bson_to_json(message).ok())
        .is_some_and(|message| message == *expected)
}

/// The digests a v5 head's file artifacts name: what a losing commit must not collect.
pub(super) fn head_digests(head: &Value) -> HashSet<BlobId> {
    head.get("artifacts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|artifact| {
            artifact
                .get("file")?
                .get("digest")?
                .as_str()
                .and_then(BlobId::from_hex)
        })
        .collect()
}

/// The filters of a [`RunQuery`] (not its position or its limit).
///
/// A run a purge has tombstoned is not filtered out: `purging` has no index, so checking it here
/// would make the listing fetch every candidate document (state included) to test one boolean. The
/// tombstone is short-lived but not instant: the sweep deletes a batch of them after deleting their
/// journals and push configs, and a crash in between leaves them until the next sweep.
/// `commit_run` still refuses to revive one.
pub(super) fn run_query_filter(query: &RunQuery) -> Document {
    let mut filter = doc! { "agent": &query.agent };
    match &query.scope {
        // An anchored, escaped prefix is a range over the index `(agent, conversation_id, ..)`.
        ConversationScope::Prefix(prefix) => {
            filter.insert(
                "conversation_id",
                doc! { "$regex": format!("^{}", regex_escape(prefix)) },
            );
        }
        ConversationScope::Exact(conversation) => {
            filter.insert("conversation_id", conversation);
        }
    }
    if let Some(statuses) = &query.statuses {
        let statuses: Vec<&str> = statuses.iter().map(|s| s.as_str()).collect();
        filter.insert("status", doc! { "$in": statuses });
    }
    if let Some(since) = query.updated_since {
        filter.insert("updated_at", doc! { "$gte": date(truncate_ms(since)) });
    }
    filter
}

/// `text` as a regular expression that matches exactly that text: every character that is not a
/// letter, a digit or `_` is escaped.
pub(super) fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

pub(super) fn push_key(run: RunId, id: &str) -> String {
    format!("{run}:{id}")
}

pub(super) fn push_from_doc(d: &Document) -> StoreResult<PushRecord> {
    let state = get_str(d, "state")?.ok_or_else(|| bad("state"))?;
    Ok(PushRecord {
        run: get_uuid(d, "run_id")?.ok_or_else(|| bad("run_id"))?,
        id: get_str(d, "id")?.ok_or_else(|| bad("id"))?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        owner: get_str(d, "owner")?.ok_or_else(|| bad("owner"))?,
        config: bson_to_json(d.get("config").ok_or_else(|| bad("config"))?)?,
        cursor: bson_to_json(d.get("cursor").ok_or_else(|| bad("cursor"))?)?,
        state: PushState::parse(&state).ok_or_else(|| bad("state"))?,
        attempts: u32::try_from(get_u64(d, "attempts")?).map_err(|_| bad("attempts"))?,
        last_error: get_str(d, "last_error")?,
        next_attempt_at: get_date(d, "next_attempt_at")?.ok_or_else(|| bad("next_attempt_at"))?,
        version: get_u64(d, "version")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        updated_at: get_date(d, "updated_at")?.ok_or_else(|| bad("updated_at"))?,
    })
}

pub(super) fn open_key(
    id: RunId,
    agent: &str,
    conversation: Option<&str>,
    status: RunStatus,
) -> String {
    match conversation {
        Some(conv) if status.is_open() => open_conversation_key(agent, conv),
        _ => format!("~{id}"),
    }
}

pub(super) fn to_i64(n: u64, what: &str) -> StoreResult<i64> {
    i64::try_from(n).map_err(|_| StoreError::InvalidInput(format!("{what} {n} exceeds i64::MAX")))
}

pub(super) fn bad(field: &str) -> StoreError {
    StoreError::Corrupt(format!(
        "missing or malformed field {field:?} in stored document"
    ))
}

pub(super) fn get_uuid(d: &Document, field: &str) -> StoreResult<Option<RunId>> {
    match d.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Binary(b)) => Uuid::from_slice(&b.bytes)
            .map(|u| Some(RunId(u)))
            .map_err(|_| bad(field)),
        Some(_) => Err(bad(field)),
    }
}

pub(super) fn get_date(d: &Document, field: &str) -> StoreResult<Option<Timestamp>> {
    match d.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::DateTime(t)) => Timestamp::from_millisecond(t.timestamp_millis())
            .map(Some)
            .map_err(|_| bad(field)),
        Some(_) => Err(bad(field)),
    }
}

pub(super) fn get_str(d: &Document, field: &str) -> StoreResult<Option<String>> {
    match d.get(field) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(bad(field)),
    }
}

pub(super) fn get_u64(d: &Document, field: &str) -> StoreResult<u64> {
    let n = match d.get(field) {
        Some(Bson::Int64(n)) => *n,
        Some(Bson::Int32(n)) => i64::from(*n),
        _ => return Err(bad(field)),
    };
    u64::try_from(n).map_err(|_| bad(field))
}

pub(super) fn run_from_doc(d: &Document) -> StoreResult<RunRecord> {
    let state = bson_to_json(d.get("state").ok_or_else(|| bad("state"))?)?;
    run_from_doc_with_state(d, state)
}

/// The run as a reader sees it in the contract release (ADR 0055): the current head when the
/// document has one (`head_version == version`), the stored `state` otherwise. The head is stored
/// beside the state on the same document, so a read that already has the document pays nothing.
///
/// A **tombstoned** run whose head is behind the version (a pre-S3 process failed a converted run
/// with `state = null`, no head and the version bumped) serves the head: it is the only readable
/// document, and serving it is the one-line repair. A head that is BSON `null` is not a head.
pub(super) fn served_from_doc(d: &Document) -> StoreResult<RunRecord> {
    let version = get_u64(d, "version")?;
    // A missing or null `head_version` is a run no commit has written a head for; a head written
    // at an older version was superseded by a commit that did not rebuild it, and is stale.
    let current = match d.get("head_version") {
        None | Some(Bson::Null) => false,
        Some(_) => get_u64(d, "head_version")? == version,
    };
    let tombstoned = matches!(d.get("state"), Some(Bson::Null));
    if (current || tombstoned)
        && let Some(head @ Bson::Document(_)) = d.get("head")
    {
        return run_from_doc_with_state(d, bson_to_json(head)?);
    }
    run_from_doc(d)
}

/// [`run_from_doc`] with the `state` already decoded: a projection may carry the head instead of
/// the state, and the record's own fields are the same either way.
pub(super) fn run_from_doc_with_state(d: &Document, state: Value) -> StoreResult<RunRecord> {
    let status = get_str(d, "status")?.ok_or_else(|| bad("status"))?;
    Ok(RunRecord {
        id: get_uuid(d, "_id")?.ok_or_else(|| bad("_id"))?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        conversation_id: get_str(d, "conversation_id")?,
        parent_id: get_uuid(d, "parent_id")?,
        status: RunStatus::parse(&status).ok_or_else(|| bad("status"))?,
        state,
        wake_at: get_date(d, "wake_at")?,
        version: get_u64(d, "version")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        updated_at: get_date(d, "updated_at")?.ok_or_else(|| bad("updated_at"))?,
    })
}

/// A document of [`MongoStore::run_header`]'s projection: the record's metadata and its lease,
/// never `state`.
pub(super) fn run_header_from_doc(d: &Document) -> StoreResult<RunHeader> {
    let status = get_str(d, "status")?.ok_or_else(|| bad("status"))?;
    Ok(RunHeader {
        id: get_uuid(d, "_id")?.ok_or_else(|| bad("_id"))?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        conversation_id: get_str(d, "conversation_id")?,
        parent_id: get_uuid(d, "parent_id")?,
        status: RunStatus::parse(&status).ok_or_else(|| bad("status"))?,
        wake_at: get_date(d, "wake_at")?,
        version: get_u64(d, "version")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        updated_at: get_date(d, "updated_at")?.ok_or_else(|| bad("updated_at"))?,
        lease_until: get_date(d, "lease_until")?,
    })
}

/// The fields [`MongoStore::commit_context`] reads: everything `commit_run` needs to build the
/// record it returns and the `open_key`, and nothing else.
pub(super) struct CommitContext {
    pub(super) version: u64,
    pub(super) agent: String,
    pub(super) conversation_id: Option<String>,
    pub(super) parent_id: Option<RunId>,
    pub(super) created_at: Timestamp,
    /// The v5 head, when one was written; a commit that appends reads its `body` generation.
    pub(super) head: Option<serde_json::Value>,
    /// The version the head was written at; a stale head names no current generation.
    pub(super) head_version: Option<u64>,
    /// The key of the run's last commit (ADR 0094, K1).
    pub(super) last_write_key: Option<String>,
}

pub(super) fn commit_context_from_doc(d: &Document) -> StoreResult<CommitContext> {
    let head = match d.get("head") {
        None | Some(Bson::Null) => None,
        Some(head) => Some(bson_to_json(head)?),
    };
    let head_version = match d.get("head_version") {
        None | Some(Bson::Null) => None,
        Some(_) => Some(get_u64(d, "head_version")?),
    };
    Ok(CommitContext {
        version: get_u64(d, "version")?,
        agent: get_str(d, "agent")?.ok_or_else(|| bad("agent"))?,
        conversation_id: get_str(d, "conversation_id")?,
        parent_id: get_uuid(d, "parent_id")?,
        created_at: get_date(d, "created_at")?.ok_or_else(|| bad("created_at"))?,
        head,
        head_version,
        last_write_key: get_str(d, "last_write_key")?,
    })
}

pub(super) fn entry_from_doc(d: &Document) -> StoreResult<JournalEntry> {
    Ok(JournalEntry {
        seq: get_u64(d, "seq")?,
        name: get_str(d, "name")?.ok_or_else(|| bad("name"))?,
        ok: d.get_bool("ok").map_err(|_| bad("ok"))?,
        payload: bson_to_json(d.get("payload").ok_or_else(|| bad("payload"))?)?,
        recorded_at: get_date(d, "recorded_at")?.ok_or_else(|| bad("recorded_at"))?,
        signature: match d.get("signature") {
            // A document written before the feature carries no member, and the writer stores
            // `null` for an entry without a signature (ADR 0068).
            None | Some(Bson::Null) => None,
            Some(Bson::String(signature)) => Some(signature.clone()),
            Some(_) => return Err(bad("signature")),
        },
    })
}

/// Decide what a driver error means to the caller and box it as the source.
///
/// Network, DNS, pool and server-selection failures, and errors the server labels transient
/// or retryable, may succeed later: `Transient`. A reply that cannot be decoded is `Corrupt`.
/// A refused login is `Unauthenticated`, a rejected argument or TLS setup is `Invalid`, and
/// any other rejected command is `Internal`: repeating it cannot help.
pub(super) fn classify(err: mongodb::error::Error) -> StoreError {
    let class = if err.contains_label("TransientTransactionError")
        || err.contains_label("RetryableWriteError")
    {
        ErrorClass::Transient
    } else {
        match err.kind.as_ref() {
            ErrorKind::Io(_)
            | ErrorKind::DnsResolve { .. }
            | ErrorKind::ConnectionPoolCleared { .. }
            | ErrorKind::ServerSelection { .. }
            | ErrorKind::Transaction { .. } => ErrorClass::Transient,
            ErrorKind::BsonDeserialization(_) | ErrorKind::InvalidResponse { .. } => {
                ErrorClass::Corrupt
            }
            ErrorKind::Authentication { .. } => ErrorClass::Unauthenticated,
            ErrorKind::InvalidArgument { .. } | ErrorKind::InvalidTlsConfig { .. } => {
                ErrorClass::Invalid
            }
            _ => ErrorClass::Internal,
        }
    };
    StoreError::Backend {
        class,
        source: Box::new(err),
    }
}

pub(crate) fn is_duplicate_key(err: &mongodb::error::Error) -> bool {
    match err.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(e)) => e.code == DUPLICATE_KEY,
        ErrorKind::Command(e) => e.code == DUPLICATE_KEY,
        ErrorKind::InsertMany(e) => e
            .write_errors
            .as_ref()
            .is_some_and(|errs| errs.iter().any(|w| w.code == DUPLICATE_KEY)),
        _ => false,
    }
}

// ---------------------------------------------------------------------------

pub(super) fn check_same_step(
    run: RunId,
    existing: JournalEntry,
    requested: JournalEntry,
) -> StoreResult<JournalEntry> {
    if existing.name != requested.name {
        return Err(StoreError::NonDeterminism {
            run,
            seq: requested.seq,
            recorded: existing.name,
            requested: requested.name,
        });
    }
    Ok(existing)
}
