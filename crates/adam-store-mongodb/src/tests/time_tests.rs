//! Time encoding.

use super::*;

/// BSON dates are milliseconds; a value before 1970 floors, as chrono's `timestamp_millis`
/// did. `date` is the one encoder a raw `purge_blobs` cutoff reaches without `truncate_ms`
/// first, so its own rule is pinned here.
#[test]
fn date_floors_before_the_epoch() {
    let at: Timestamp = "1969-12-31T23:59:59.999500Z".parse().expect("a timestamp");
    let Bson::DateTime(stored) = date(at) else {
        panic!("a timestamp is stored as a BSON date");
    };
    assert_eq!(stored.timestamp_millis(), -1);
}
