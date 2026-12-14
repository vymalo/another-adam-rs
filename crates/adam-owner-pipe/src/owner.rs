//! Who a client expects to find at the other end of a pipe.

#[cfg(any(windows, test))]
use crate::sddl::is_user_sid;

/// The account the process at the server end of a pipe must run as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpectedOwner {
    /// The account of the process that connects.
    CurrentUser,
    /// An account named by its SID in the string form (`S-1-5-21-...`).
    Sid(String),
}

/// The server at the other end of the pipe does not run as the expected account, or its account
/// could not be read. The client has sent nothing to it.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the pipe server does not run as the expected account")]
pub struct WrongServer;

/// Whether `found`, the SID of the server process's account, is `expected`.
///
/// Both are the string form that Windows gives, which has one spelling for a SID, so the comparison
/// is exact. Text that is not a SID never matches, not even itself.
#[cfg(any(windows, test))]
pub(crate) fn same_account(expected: &str, found: &str) -> bool {
    is_user_sid(expected) && is_user_sid(found) && expected == found
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "S-1-5-21-1004336348-1177238915-682003330-1000";

    #[test]
    fn the_same_sid_matches() {
        assert!(same_account(ME, ME));
    }

    #[test]
    fn another_account_does_not_match() {
        assert!(!same_account(
            ME,
            "S-1-5-21-1004336348-1177238915-682003330-1001"
        ));
        assert!(!same_account(ME, "S-1-5-18"));
        assert!(!same_account(
            ME,
            "S-1-5-21-1004336348-1177238915-682003330-100"
        ));
    }

    #[test]
    fn text_that_is_not_a_sid_never_matches() {
        assert!(!same_account("", ""));
        assert!(!same_account("everyone", "everyone"));
        assert!(!same_account(ME, ""));
        assert!(!same_account(
            "S-1-5-21)(A;;GA;;;WD",
            "S-1-5-21)(A;;GA;;;WD"
        ));
    }
}
