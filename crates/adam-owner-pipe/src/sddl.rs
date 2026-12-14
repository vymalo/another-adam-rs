//! The security descriptor of an owner-only pipe, as SDDL text.

/// Why a string is not a user SID this crate puts in a descriptor.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("not a SID in the string form S-R-I-S...")]
pub struct SidError;

/// Whether `sid` is made of `S-1-`, digits and dashes, as a SID in the string form is.
pub(crate) fn is_user_sid(sid: &str) -> bool {
    sid.starts_with("S-1-")
        && sid.len() <= 184
        && sid
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-' || b == b'S')
        && !sid.ends_with('-')
        && !sid.contains("--")
}

/// The SDDL of a descriptor with one rule: `sid` may do anything, and nobody else may do anything.
///
/// `D:P` is a protected DACL (no rule is inherited) and the one `A` entry allows `GA`, all access,
/// to `sid`. There is no entry for the system, the administrators or `Everyone`; an account that
/// is not `sid` is refused when it opens the pipe or makes an instance of it.
///
/// # Errors
///
/// [`SidError`] when `sid` is not made of `S-`, digits and dashes: the text goes into a format
/// that has its own syntax, and a SID never needs more.
pub fn owner_only_sddl(sid: &str) -> Result<String, SidError> {
    if !is_user_sid(sid) {
        return Err(SidError);
    }
    Ok(format!("D:P(A;;GA;;;{sid})"))
}

/// The SDDL of a descriptor for a directory: as [`owner_only_sddl`], and the entry is inherited by
/// the files (`OI`) and the directories (`CI`) made in it, so what is made in the directory is
/// the user's alone too.
///
/// # Errors
///
/// [`SidError`] as [`owner_only_sddl`].
pub fn owner_only_directory_sddl(sid: &str) -> Result<String, SidError> {
    if !is_user_sid(sid) {
        return Err(SidError);
    }
    Ok(format!("D:P(A;OICI;GA;;;{sid})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_sid_gives_one_allow_entry_in_a_protected_dacl() {
        assert_eq!(
            owner_only_sddl("S-1-5-21-1004336348-1177238915-682003330-1000").unwrap(),
            "D:P(A;;GA;;;S-1-5-21-1004336348-1177238915-682003330-1000)"
        );
    }

    #[test]
    fn a_directory_entry_is_inherited_and_still_one() {
        let sddl = owner_only_directory_sddl("S-1-5-21-1-2-3-1000").unwrap();
        assert_eq!(sddl, "D:P(A;OICI;GA;;;S-1-5-21-1-2-3-1000)");
        assert_eq!(sddl.matches("(A;").count(), 1);
        assert_eq!(owner_only_directory_sddl("WD"), Err(SidError));
    }

    #[test]
    fn text_that_is_not_a_sid_is_refused() {
        for bad in [
            "",
            "S-1-",
            "everyone",
            "WD",
            "S-1-5-21)(A;;GA;;;WD",
            "S-1-5-21-1 ",
            "S-1-5--21",
            "S-2-5-21",
        ] {
            assert_eq!(owner_only_sddl(bad), Err(SidError), "{bad:?}");
        }
    }

    #[test]
    fn the_descriptor_has_no_entry_for_anyone_else() {
        let sddl = owner_only_sddl("S-1-5-21-1-2-3-1000").unwrap();
        assert_eq!(sddl.matches("(A;").count(), 1);
        assert!(!sddl.contains("WD"), "Everyone");
        assert!(!sddl.contains("SY"), "the system");
        assert!(!sddl.contains("BA"), "the administrators");
        assert!(sddl.starts_with("D:P"));
    }
}
