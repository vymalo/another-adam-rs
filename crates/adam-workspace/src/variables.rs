//! The variables a repository sets for its run pod, and the names it may never set (ADR 0052
//! decision 5, amended 2026-12-12).
//!
//! A repository's `devcontainer.json` may set `containerEnv` and `remoteEnv`. They become variables
//! of the run pod's container, so every command of the run sees them. They are **repository-controlled
//! input**, so three rules hold:
//!
//! * A name the coder, the pod template or the run environment sets or reserves is never
//!   overridden ([`ReservedVariables`]). One collision refuses **the whole set**, and the refusal
//!   names the variable and never a value.
//! * A value is never shown, logged or recorded outside the pod. What is recorded for a person is
//!   the list of names and a digest ([`RepositoryVariables::names`], [`RepositoryVariables::digest`]).
//! * Values are text, taken as written: `${localEnv:NAME}` and the other `${...}` forms are not
//!   expanded, so nothing of the coder's environment reaches the pod.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use sha2::{Digest, Sha256};

use crate::EnvError;
use crate::environment::DENIED_ENV;

/// The most variables a repository may set.
pub const MAX_VARIABLES: usize = 64;

/// The longest value, in bytes.
pub const MAX_VARIABLE_BYTES: usize = 8 * 1024;

/// The longest name, in bytes.
pub const MAX_NAME_BYTES: usize = 128;

/// The names (and name prefixes) a repository may not set. Matching ignores ASCII case, so that
/// `https_proxy` does not slip past `HTTPS_PROXY`.
///
/// Whoever runs a command adds what it knows: the pod template's own variables, the secrets the
/// coder hides from commands, the names its children need (`PATH`, `HOME`, ...), and the names the
/// exec wrapper sets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReservedVariables {
    names: BTreeSet<String>,
    prefixes: BTreeSet<String>,
}

impl ReservedVariables {
    /// Nothing reserved.
    pub fn new() -> Self {
        Self::default()
    }

    /// What the run environment itself reserves: [`DENIED_ENV`] (the variables that change how a
    /// program starts: `PATH`, `HOME`, `LANG`, `TMPDIR`, `BASH_ENV`, `ENV`, `IFS`) and every `LD_`
    /// name. It is the list a hook may not add either, so a repository holds to the same rule.
    pub fn of_the_run_environment() -> Self {
        Self::new()
            .with_names(DENIED_ENV.iter().copied())
            .with_prefixes(["LD_"])
    }

    /// Reserve these exact names.
    #[must_use]
    pub fn with_names<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.names
            .extend(names.into_iter().map(|n| n.as_ref().to_ascii_uppercase()));
        self
    }

    /// Reserve every name that starts with one of these prefixes.
    #[must_use]
    pub fn with_prefixes<I, S>(mut self, prefixes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.prefixes.extend(
            prefixes
                .into_iter()
                .map(|p| p.as_ref().to_ascii_uppercase()),
        );
        self
    }

    /// Everything `other` reserves, too.
    #[must_use]
    pub fn merged(mut self, other: &Self) -> Self {
        self.names.extend(other.names.iter().cloned());
        self.prefixes.extend(other.prefixes.iter().cloned());
        self
    }

    /// Whether `name` is reserved.
    pub fn contains(&self, name: &str) -> bool {
        let upper = name.to_ascii_uppercase();
        self.names.contains(&upper) || self.prefixes.iter().any(|p| upper.starts_with(p.as_str()))
    }

    /// Whether nothing is reserved.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty() && self.prefixes.is_empty()
    }
}

/// The variables a repository set: checked names, values as written. `Debug` shows the names only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RepositoryVariables {
    values: BTreeMap<String, String>,
}

impl fmt::Debug for RepositoryVariables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RepositoryVariables")
            .field("names", &self.names())
            .finish_non_exhaustive()
    }
}

impl RepositoryVariables {
    /// No variables.
    pub fn none() -> Self {
        Self::default()
    }

    /// Check and keep `values`.
    ///
    /// # Errors
    ///
    /// [`EnvError::Refused`] naming the variable (never a value) when a name is not a variable name
    /// or is too long, a value has a NUL byte or is too long, or there are more than
    /// [`MAX_VARIABLES`].
    pub fn new(values: BTreeMap<String, String>) -> Result<Self, EnvError> {
        if values.len() > MAX_VARIABLES {
            return Err(EnvError::Refused(format!(
                "the repository sets {} variables; the limit is {MAX_VARIABLES}",
                values.len()
            )));
        }
        for (name, value) in &values {
            if !is_name(name) {
                return Err(EnvError::Refused(format!(
                    "{} is not a variable name (letters, digits and `_`, not starting with a digit, at most {MAX_NAME_BYTES} bytes)",
                    shown(name)
                )));
            }
            if value.contains('\0') {
                return Err(EnvError::Refused(format!(
                    "the value of {name} has a NUL byte"
                )));
            }
            if value.len() > MAX_VARIABLE_BYTES {
                return Err(EnvError::Refused(format!(
                    "the value of {name} is {} bytes; the limit is {MAX_VARIABLE_BYTES}",
                    value.len()
                )));
            }
        }
        Ok(Self { values })
    }

    /// Whether the repository set none.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    /// How many.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// The names, sorted. This is what is recorded and shown.
    pub fn names(&self) -> Vec<&str> {
        self.values.keys().map(String::as_str).collect()
    }

    /// The names and values, for the one place that sets them in the pod.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.values.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Names the whole set, values included, without revealing a value: it changes when a name or a
    /// value does, so a pod made with other variables is told apart.
    pub fn digest(&self) -> String {
        let mut hash = Sha256::new();
        for (name, value) in &self.values {
            hash.update((name.len() as u64).to_be_bytes());
            hash.update(name.as_bytes());
            hash.update((value.len() as u64).to_be_bytes());
            hash.update(value.as_bytes());
        }
        format!("{:x}", hash.finalize())
    }

    /// The names that collide with `reserved`, sorted.
    pub fn collisions(&self, reserved: &ReservedVariables) -> Vec<&str> {
        self.values
            .keys()
            .filter(|name| reserved.contains(name))
            .map(String::as_str)
            .collect()
    }

    /// Refuse the **whole set** when one name is reserved: failing closed, nothing is set.
    ///
    /// # Errors
    ///
    /// [`EnvError::Refused`] naming every colliding variable and no value.
    pub fn check(&self, reserved: &ReservedVariables) -> Result<(), EnvError> {
        let hit = self.collisions(reserved);
        if hit.is_empty() {
            return Ok(());
        }
        Err(EnvError::Refused(format!(
            "the repository sets {} that the coder or the run's pod template sets or reserves: {}. A repository may add variables, never replace one; nothing of its `containerEnv` or `remoteEnv` was set",
            if hit.len() == 1 {
                "a variable"
            } else {
                "variables"
            },
            hit.join(", ")
        )))
    }
}

/// A name `env` and a shell both take as a variable, within the length limit.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= MAX_NAME_BYTES
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A name that may not be one, shown safely: escaped and cut.
fn shown(name: &str) -> String {
    let cut: String = name.chars().take(40).collect();
    format!("{cut:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> RepositoryVariables {
        RepositoryVariables::new(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn reserved_names_match_without_regard_to_case_and_by_prefix() {
        let reserved = ReservedVariables::new()
            .with_names(["HTTPS_PROXY"])
            .with_prefixes(["LC_"]);
        assert!(reserved.contains("https_proxy"));
        assert!(reserved.contains("LC_ALL"));
        assert!(!reserved.contains("MY_HTTPS_PROXY"));
        assert!(!reserved.contains("LOCALE"));
    }

    #[test]
    fn the_run_environment_reserves_what_changes_how_a_program_starts() {
        let reserved = ReservedVariables::of_the_run_environment();
        for name in [
            "PATH",
            "home",
            "BASH_ENV",
            "IFS",
            "LD_PRELOAD",
            "ld_library_path",
        ] {
            assert!(reserved.contains(name), "{name}");
        }
        assert!(!reserved.contains("CI"));
    }

    #[test]
    fn one_collision_refuses_the_whole_set_and_names_it_but_not_the_value() {
        let reserved = ReservedVariables::new().with_names(["GITHUB_TOKEN"]);
        let set = vars(&[("OK", "fine"), ("github_token", "sentinel-value-1")]);
        let Err(EnvError::Refused(why)) = set.check(&reserved) else {
            panic!("refused");
        };
        assert!(why.contains("github_token"), "{why}");
        assert!(
            !why.contains("sentinel-value-1") && !why.contains("fine"),
            "{why}"
        );
        assert!(vars(&[("OK", "x")]).check(&reserved).is_ok());
    }

    #[test]
    fn a_name_that_is_not_a_name_and_a_value_that_is_too_big_are_refused_without_the_value() {
        for (name, value) in [("1A", "v"), ("A-B", "v"), ("", "v"), ("A", "a\0b")] {
            let got =
                RepositoryVariables::new(BTreeMap::from([(name.to_owned(), value.to_owned())]));
            assert!(matches!(got, Err(EnvError::Refused(_))), "{name:?}");
        }
        let big = RepositoryVariables::new(BTreeMap::from([(
            "A".to_owned(),
            "x".repeat(MAX_VARIABLE_BYTES + 1),
        )]));
        let Err(EnvError::Refused(why)) = big else {
            panic!("refused");
        };
        assert!(!why.contains("xxxx"), "{why}");
    }

    #[test]
    fn debug_and_the_digest_never_show_a_value() {
        let set = vars(&[("A", "secret-looking")]);
        assert!(!format!("{set:?}").contains("secret-looking"));
        assert!(!set.digest().contains("secret-looking"));
        assert_ne!(set.digest(), vars(&[("A", "other")]).digest());
        assert_ne!(set.digest(), vars(&[("B", "secret-looking")]).digest());
        assert_eq!(set.names(), ["A"]);
    }
}
