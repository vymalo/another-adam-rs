//! Counting the rows of a body insert.

use super::body_insert_is_complete;

/// The completeness check counts a duplicate key as a row that is there, and nothing else: a
/// partial insert must fail the check so the commit aborts before the CAS.
#[test]
fn a_body_insert_is_complete_only_when_every_row_landed() {
    assert!(body_insert_is_complete(3, 0, 3), "all inserted");
    assert!(
        body_insert_is_complete(2, 1, 3),
        "two inserted and one already there"
    );
    assert!(body_insert_is_complete(0, 3, 3), "a retry of the whole set");
    assert!(
        !body_insert_is_complete(2, 0, 3),
        "one row missing, nothing accounts for it"
    );
    assert!(
        !body_insert_is_complete(1, 1, 3),
        "one row landed, one duplicate, one lost"
    );
    assert!(!body_insert_is_complete(3, 1, 3), "more rows than asked");
}
