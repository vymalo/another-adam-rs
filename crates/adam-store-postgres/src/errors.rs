//! What a refusal of one of the store's functions stands for.

use super::*;

/// What a call knows when one of the store's functions refuses with an `AD` SQLSTATE: the run it
/// names, the version a commit expected, and the journal step a `journal_put` asked for.
#[derive(Clone, Copy, Debug)]
pub(super) struct Call<'a> {
    pub(super) run: RunId,
    /// The version a commit expected; `0` for a call that expects none.
    pub(super) expected: u64,
    /// The step a journal append asked for: its sequence number and its name.
    pub(super) step: Option<(u64, &'a str)>,
}

/// The [`StoreError`] one of adam's own SQLSTATEs stands for (ADR 0082, decision 4; the codes and
/// their classes are `adam_postgres::AdamSqlState`), or the driver's error back when it carries
/// none of them, for the caller's own mapping.
pub(super) fn refused(
    err: tokio_postgres::Error,
    call: Call<'_>,
) -> Result<StoreError, tokio_postgres::Error> {
    let built = match (AdamSqlState::of(&err), err.as_db_error()) {
        (Some(state), Some(db)) => refusal(state, db.message(), db.detail(), call),
        _ => return Err(err),
    };
    // An `AD002` outside a journal append has no step to name: its class is still the table's.
    Ok(built.unwrap_or_else(|| classify(err)))
}

/// [`refused`]'s table, apart from the driver: the variant each code is, built from the error's
/// message and `DETAIL`. `None` for a non-determinism the call cannot describe (no step).
pub(super) fn refusal(
    state: AdamSqlState,
    message: &str,
    detail: Option<&str>,
    call: Call<'_>,
) -> Option<StoreError> {
    Some(match state {
        AdamSqlState::InvalidInput => StoreError::InvalidInput(message.to_owned()),
        AdamSqlState::NonDeterminism => {
            let (seq, requested) = call.step?;
            StoreError::NonDeterminism {
                run: call.run,
                seq,
                recorded: detail.unwrap_or_default().to_owned(),
                requested: requested.to_owned(),
            }
        }
        AdamSqlState::Corrupt => StoreError::Corrupt(message.to_owned()),
        // A live attempt's differing body row: the version did not move, as the Rust body write
        // reports it today.
        AdamSqlState::Conflict => StoreError::Conflict {
            run: call.run,
            expected: call.expected,
            actual: call.expected,
        },
    })
}
