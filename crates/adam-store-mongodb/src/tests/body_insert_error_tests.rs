//! Reading a body insert's error.

use mongodb::bson::{doc, from_document};
use mongodb::error::{ErrorKind, InsertManyError};

use super::body_insert_counts;

fn insert_many(write_errors: bool, write_concern: bool) -> mongodb::error::Error {
    let mut document = doc! {};
    if write_errors {
        document.insert(
            "writeErrors",
            vec![doc! {
                "index": 0_i32,
                "code": 11000_i32,
                "errmsg": "duplicate key",
            }],
        );
    }
    if write_concern {
        document.insert(
            "writeConcernError",
            doc! {
                "code": 100_i32,
                "codeName": "UnsatisfiableWriteConcern",
                "errmsg": "not enough data-bearing nodes",
            },
        );
    }
    let error: InsertManyError = from_document(document).expect("an insert-many answer");
    mongodb::error::Error::from(ErrorKind::InsertMany(error))
}

/// A write-concern error is not a completeness answer, even when every write error is a
/// duplicate: the write may or may not have landed, so the commit must abort.
#[test]
fn body_insert_counts_aborts_on_a_write_concern_error() {
    assert_eq!(
        body_insert_counts(&insert_many(true, true), 2),
        None,
        "a duplicate plus a write-concern failure is not complete"
    );
    assert_eq!(
        body_insert_counts(&insert_many(false, true), 2),
        None,
        "a write-concern failure alone is not complete"
    );
    assert_eq!(
        body_insert_counts(&insert_many(true, false), 2),
        Some((1, 1)),
        "a duplicate alone is a row that is already there"
    );
}
