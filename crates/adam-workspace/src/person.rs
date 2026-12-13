//! Whose mirrors a handle works in: one mirror for each person and repository (ADR 0041, the
//! amendment of 2026-11-24 on decision 3; issue 122).
//!
//! The mirror of a repository is `git/<host>/<owner>/<name>.git`, shared by every run of that
//! repository. Two people on one repository could read each other's unpushed `agent/*` branches
//! and the `worktrees/` directories of each other's runs through it. A [`PersonLabel`] puts one
//! more directory between `git/` and the host, `git/p-<label>/<host>/<owner>/<name>.git`, and a run
//! pod mounts only the mirror its own slots are in.
//!
//! The label is **not the pseudonym**. It is `base64url(SHA-256("adam-rs/mirror-person/v1" 0x00
//! pseudonym))`, 43 characters, so that a path or a log line that names it never carries the
//! pseudonym the orchestrator and the journal use. The function is one way and has no key: it does
//! not hide a pseudonym from someone who has it (they compute the label), it keeps the label from
//! giving the pseudonym away. Its [`Debug`](std::fmt::Debug) prints no text.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use crate::error::{WorkspaceError, WorkspaceResult};

/// The length of a pseudonym of `identity/v1`: 43 characters of unpadded base64url.
const PSEUDONYM_LEN: usize = 43;

/// What a directory of a person's mirrors starts with, so that a label is never read as an option
/// by `git` and is told apart from a host.
const DIR_PREFIX: &str = "p-";

/// The domain of the hash, so that no other use of SHA-256 over a pseudonym gives a label.
const DOMAIN: &[u8] = b"adam-rs/mirror-person/v1\0";

/// A person, as the coder names their mirrors: see the module comment of `person.rs`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PersonLabel(String);

impl PersonLabel {
    /// The label of the person whose pseudonym is `pseudonym` (`sub` of the verified assertion).
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] when `pseudonym` is not 43 characters of `A-Za-z0-9_-`. The run
    /// is refused: there is no fallback to another mirror. The text never repeats `pseudonym`.
    pub fn from_pseudonym(pseudonym: &str) -> WorkspaceResult<Self> {
        let shaped = pseudonym.len() == PSEUDONYM_LEN
            && pseudonym
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        if !shaped {
            return Err(WorkspaceError::Invalid(
                "the person's pseudonym is not 43 characters of base64url, so no mirror can be named for it"
                    .to_owned(),
            ));
        }
        let digest = Sha256::new()
            .chain_update(DOMAIN)
            .chain_update(pseudonym.as_bytes())
            .finalize();
        Ok(Self(format!(
            "{DIR_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(digest)
        )))
    }

    /// The label as a directory name, `p-` and 43 characters.
    pub(crate) fn dir(&self) -> &str {
        &self.0
    }

    /// The label a directory name is, or `None` when it is not the name of a person's directory.
    /// What the sweep of mirrors and the metadata of a slot read back.
    pub(crate) fn parse_dir(name: &str) -> Option<Self> {
        let rest = name.strip_prefix(DIR_PREFIX)?;
        let shaped = rest.len() == PSEUDONYM_LEN
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        shaped.then(|| Self(name.to_owned()))
    }
}

impl fmt::Debug for PersonLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PersonLabel(..)")
    }
}

/// Whose mirrors a handle makes and opens. Closed: a new case must fail to compile where it is
/// matched.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MirrorScope {
    /// One mirror for each repository, shared by every run: the layout before this change, and
    /// the only one while the deployment does not verify people (`PERSON_MODE=off`).
    Shared,
    /// The mirrors of one verified person.
    Person(PersonLabel),
    /// The deployment verifies people and this handle has none: it makes and opens **no** mirror
    /// ([`WorkspaceError::NoPerson`]). It can still list and remove what exists.
    NoPerson,
}

impl MirrorScope {
    /// The directory between `git/` and the host, if the scope has one.
    pub(crate) fn dir(&self) -> WorkspaceResult<Option<&str>> {
        match self {
            Self::Shared => Ok(None),
            Self::Person(label) => Ok(Some(label.dir())),
            Self::NoPerson => Err(WorkspaceError::NoPerson),
        }
    }

    /// The scope a slot's metadata names: `None` is the shared layout.
    pub(crate) fn from_meta(person: Option<&str>) -> WorkspaceResult<Self> {
        match person {
            None => Ok(Self::Shared),
            Some(name) => PersonLabel::parse_dir(name)
                .map(Self::Person)
                .ok_or_else(|| {
                    WorkspaceError::Corrupt(
                        "a slot's metadata names a person's mirror that is not a label".to_owned(),
                    )
                }),
        }
    }

    /// What the metadata of a slot made in this scope records.
    pub(crate) fn to_meta(&self) -> WorkspaceResult<Option<String>> {
        Ok(self.dir()?.map(str::to_owned))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADA: &str = "ada_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    const BOB: &str = "bob-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

    #[test]
    fn the_test_pseudonyms_are_the_right_length() {
        assert_eq!(ADA.len(), PSEUDONYM_LEN);
        assert_eq!(BOB.len(), PSEUDONYM_LEN);
    }

    #[test]
    fn a_label_is_a_fixed_function_of_the_pseudonym_and_differs_per_person() {
        let ada = PersonLabel::from_pseudonym(ADA).unwrap();
        assert_eq!(ada, PersonLabel::from_pseudonym(ADA).unwrap());
        assert_ne!(ada, PersonLabel::from_pseudonym(BOB).unwrap());
        assert_eq!(ada.dir().len(), 2 + 43);
        assert!(ada.dir().starts_with("p-"));
    }

    #[test]
    fn a_label_does_not_contain_the_pseudonym_and_its_debug_prints_nothing_of_it() {
        let ada = PersonLabel::from_pseudonym(ADA).unwrap();
        assert!(!ada.dir().contains(ADA));
        assert!(!ada.dir().contains(&ADA[..8]));
        let shown = format!("{ada:?} {:?}", MirrorScope::Person(ada.clone()));
        assert!(!shown.contains(ada.dir()), "{shown}");
        assert!(!shown.contains(&ada.dir()[2..10]), "{shown}");
    }

    #[test]
    fn a_pseudonym_of_another_shape_is_invalid_and_never_repeated() {
        for bad in [
            "",
            "short",
            &ADA[..42],
            &format!("{ADA}x"),
            // The right length, with a character a path must not hold.
            &format!("{}/", &ADA[..42]),
            &format!("{}.", &ADA[..42]),
            &format!("{}=", &ADA[..42]),
            &format!("{} ", &ADA[..42]),
            &format!("{}\u{e9}", &ADA[..41]),
        ] {
            let err = PersonLabel::from_pseudonym(bad).unwrap_err();
            assert!(matches!(err, WorkspaceError::Invalid(_)), "{bad:?}");
            assert!(!err.to_string().contains(bad) || bad.is_empty(), "{err}");
        }
    }

    #[test]
    fn a_label_reads_back_from_its_directory_and_nothing_else_does() {
        let ada = PersonLabel::from_pseudonym(ADA).unwrap();
        assert_eq!(PersonLabel::parse_dir(ada.dir()), Some(ada.clone()));
        for other in [
            "github.com",
            "p-",
            "p-short",
            "local",
            &format!("q-{}", &ada.dir()[2..]),
            &format!("{}x", ada.dir()),
            &format!("p-{}/", &ada.dir()[2..44]),
        ] {
            assert_eq!(PersonLabel::parse_dir(other), None, "{other}");
        }
    }

    #[test]
    fn a_scope_without_a_person_names_no_directory() {
        assert!(matches!(
            MirrorScope::NoPerson.dir(),
            Err(WorkspaceError::NoPerson)
        ));
        assert_eq!(MirrorScope::Shared.dir().unwrap(), None);
    }

    #[test]
    fn metadata_round_trips_and_a_bad_name_is_corrupt() {
        let scope = MirrorScope::Person(PersonLabel::from_pseudonym(ADA).unwrap());
        let meta = scope.to_meta().unwrap();
        assert_eq!(MirrorScope::from_meta(meta.as_deref()).unwrap(), scope);
        assert_eq!(MirrorScope::from_meta(None).unwrap(), MirrorScope::Shared);
        assert!(matches!(
            MirrorScope::from_meta(Some("../x")),
            Err(WorkspaceError::Corrupt(_))
        ));
    }
}
