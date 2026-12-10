//! The write concern.

use mongodb::options::Acknowledgment;

use super::*;

/// A store acknowledges from the journal, and what the URI asked for stays.
#[test]
fn the_journal_is_added_and_the_uris_own_concern_is_kept() {
    let none = journaled(None);
    assert_eq!(none.journal, Some(true));
    assert_eq!(
        none.w, None,
        "no `w` is invented: the server's default applies"
    );

    let uri = WriteConcern::builder()
        .w(Acknowledgment::Majority)
        .w_timeout(Duration::from_secs(5))
        .journal(false)
        .build();
    let kept = journaled(Some(&uri));
    assert_eq!(kept.w, Some(Acknowledgment::Majority));
    assert_eq!(kept.w_timeout, Some(Duration::from_secs(5)));
    assert_eq!(
        kept.journal,
        Some(true),
        "`journal=false` is raised, never kept"
    );
}
