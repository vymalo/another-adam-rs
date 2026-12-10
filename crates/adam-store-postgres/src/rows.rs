//! The converters from rows to records and the server version check.

use super::*;

/// The first text above every text that starts with `prefix` in the "C" collation (byte order):
/// the prefix and the highest code point. Any text with the prefix is below it, and the
/// `starts_with` of the statement makes the bound's looseness harmless.
pub(super) fn prefix_end(prefix: &str) -> String {
    let mut end = prefix.to_owned();
    end.push(char::MAX);
    end
}

pub(super) fn to_i64(n: u64, what: &str) -> StoreResult<i64> {
    i64::try_from(n).map_err(|_| StoreError::InvalidInput(format!("{what} {n} exceeds i64::MAX")))
}

/// A [`Timestamp`] as the driver binds it: `postgres-types`' `with-jiff-0_2` maps
/// `jiff::Timestamp` to `TIMESTAMPTZ` (microseconds since 2000, the bytes chrono wrote), so the
/// store converts at the edge instead of carrying a bridge type of its own.
pub(super) fn sql_time(t: Timestamp) -> jiff::Timestamp {
    t.0
}

/// One column of a row, by name. A failure here is stored data that breaks an invariant (or a
/// schema the store does not expect): `Corrupt`, never retried for ever.
pub(super) fn decode<'a, T: FromSql<'a>>(row: &'a Row, column: &str) -> StoreResult<T> {
    row.try_get(column).map_err(corrupt_source)
}

/// One column of a row, by position (an expression without a name).
pub(super) fn decode_at<'a, T: FromSql<'a>>(row: &'a Row, index: usize) -> StoreResult<T> {
    row.try_get(index).map_err(corrupt_source)
}

pub(super) fn corrupt_source(err: tokio_postgres::Error) -> StoreError {
    StoreError::Backend {
        class: ErrorClass::Corrupt,
        source: Box::new(err),
    }
}

/// A row of [`served_columns`]: the record with the document a reader is served as its `state`.
pub(super) fn run_from_row(row: &Row) -> StoreResult<RunRecord> {
    let mut run = run_metadata_from_row(row)?;
    run.state = decode(row, "served")?;
    Ok(run)
}

/// A row of [`RUN_HEADER_COLUMNS`]: the record's metadata and its lease, never `state`.
pub(super) fn run_header_from_row(row: &Row) -> StoreResult<RunHeader> {
    let status: String = decode(row, "status")?;
    let version: i64 = decode(row, "version")?;
    Ok(RunHeader {
        id: RunId(decode(row, "id")?),
        agent: decode(row, "agent")?,
        conversation_id: decode(row, "conversation_id")?,
        parent_id: decode::<Option<Uuid>>(row, "parent_id")?.map(RunId),
        status: RunStatus::parse(&status)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown run status {status:?}")))?,
        wake_at: opt_time(row, "wake_at")?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupt(format!("negative version {version}")))?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
        lease_until: opt_time(row, "lease_until")?,
    })
}

/// A row of [`RUN_METADATA_COLUMNS`]: the record a write returns, whose `state` is
/// [`Value::Null`].
pub(super) fn run_metadata_from_row(row: &Row) -> StoreResult<RunRecord> {
    let status: String = decode(row, "status")?;
    let version: i64 = decode(row, "version")?;
    Ok(RunRecord {
        id: RunId(decode(row, "id")?),
        agent: decode(row, "agent")?,
        conversation_id: decode(row, "conversation_id")?,
        parent_id: decode::<Option<Uuid>>(row, "parent_id")?.map(RunId),
        status: RunStatus::parse(&status)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown run status {status:?}")))?,
        state: Value::Null,
        wake_at: opt_time(row, "wake_at")?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupt(format!("negative version {version}")))?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
    })
}

pub(super) fn time(row: &Row, column: &str) -> StoreResult<Timestamp> {
    decode::<jiff::Timestamp>(row, column).map(Timestamp)
}

pub(super) fn opt_time(row: &Row, column: &str) -> StoreResult<Option<Timestamp>> {
    decode::<Option<jiff::Timestamp>>(row, column).map(|at| at.map(Timestamp))
}

pub(super) fn push_from_row(row: &Row) -> StoreResult<PushRecord> {
    let state: String = decode(row, "state")?;
    let version: i64 = decode(row, "version")?;
    let attempts: i32 = decode(row, "attempts")?;
    Ok(PushRecord {
        run: RunId(decode(row, "run_id")?),
        id: decode(row, "id")?,
        agent: decode(row, "agent")?,
        owner: decode(row, "owner")?,
        config: decode(row, "config")?,
        cursor: decode(row, "cursor")?,
        state: PushState::parse(&state)
            .ok_or_else(|| StoreError::Corrupt(format!("unknown push state {state:?}")))?,
        attempts: u32::try_from(attempts)
            .map_err(|_| StoreError::Corrupt(format!("negative attempts {attempts}")))?,
        last_error: decode(row, "last_error")?,
        next_attempt_at: time(row, "next_attempt_at")?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupt(format!("negative version {version}")))?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
    })
}

pub(super) fn entry_from_row(row: &Row) -> StoreResult<JournalEntry> {
    let seq: i64 = decode(row, "seq")?;
    Ok(JournalEntry {
        seq: u64::try_from(seq).map_err(|_| StoreError::Corrupt(format!("negative seq {seq}")))?,
        name: decode(row, "name")?,
        ok: decode(row, "ok")?,
        payload: decode(row, "payload")?,
        recorded_at: time(row, "recorded_at")?,
        signature: decode(row, "signature")?,
    })
}

/// The server's `server_version_num` (for example `180007` for 18.7).
pub(super) async fn server_version_num(client: &ClientWrapper) -> StoreResult<i32> {
    let stmt = client
        .prepare_cached("SELECT current_setting('server_version_num')::integer")
        .await
        .map_err(classify)?;
    client
        .query_one(&stmt, &[])
        .await
        .map_err(classify)
        .and_then(|row| decode_at(&row, 0))
}

/// Refuse a server older than `floor` (a `server_version_num`): [`StoreError::InvalidInput`], so a
/// binary exits 78 and a supervisor does not restart it into the same refusal.
pub(super) fn check_server_version(num: i32, floor: i32) -> StoreResult<()> {
    if num >= floor {
        return Ok(());
    }
    Err(StoreError::InvalidInput(format!(
        "PostgreSQL {}.{} is older than {}, the oldest server adam-store-postgres supports (ADR \
         0082): upgrade the server before this release; nothing was changed",
        num / 10_000,
        num % 10_000,
        floor / 10_000,
    )))
}
