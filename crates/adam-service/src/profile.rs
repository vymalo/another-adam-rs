//! The profiles of the one agent binary (ADR 0109, decision 7).
//!
//! `adam-agent` serves one profile for the whole life of the process, chosen at start by
//! `ADAM_PROFILE`. A [`Profile`] says what the profile is: where its agent folder comes from, which
//! tool bundle its serving path binds (`def.bind(tools)`), the access tier it starts from and its
//! table of settings. The owner of each profile builds its value (`adam-agent` for `chat`,
//! `adam-coder` for `coder`); this module holds the type and the two rules every profile shares:
//!
//! - [`Profile::select`] reads `ADAM_PROFILE`; a name that is not a profile is a configuration
//!   error (exit 78);
//! - [`Profile::foreign_settings`] names the variables in the environment that belong only to
//!   another profile; the binary stops with exit 78 for them, naming each variable, never its
//!   value.

use adam_config::Key;

use crate::ConfigError;

/// The variable that picks the profile. It is read from the process environment before the
/// configuration file, because the profile decides which table the file is read against, so it has
/// no key.
pub const PROFILE_ENV: &str = "ADAM_PROFILE";

/// Variables that other programs read too (git reads its own author identity), so a pod can carry
/// them for a reason that has nothing to do with the profile. They never count as another
/// profile's settings.
pub const AMBIENT: &[&str] = &["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL"];

/// Where a profile's agent folder comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentFolder {
    /// The folder `ADAM_AGENT_DIR` names; there is no default, so the variable is required.
    FromDir,
    /// The folder embedded in the binary, unless `ADAM_AGENT_DIR` names another.
    Embedded,
}

/// The tool bundle a profile binds with `def.bind(tools)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolBundle {
    /// The built-in tools only; the folder's `mcp.json` adds the rest.
    Builtin,
    /// The coder's tools: workspace, files, commands, checks, git and pull requests.
    Coder,
}

/// One profile of `adam-agent`.
#[derive(Debug, Clone, Copy)]
pub struct Profile {
    /// The name `ADAM_PROFILE` takes: `chat` or `coder`.
    pub name: &'static str,
    /// Where its agent folder comes from.
    pub folder: AgentFolder,
    /// The tools its serving path binds.
    pub tools: ToolBundle,
    /// The access tier it starts from, when it has tiers (ADR 0106); `None` for a profile without.
    pub default_access_tier: Option<&'static str>,
    /// Its table of settings: the rows every profile shares ([`crate::KEYS`]) and its own.
    pub table: fn() -> &'static [Key],
    /// Where the committed JSON Schema of that table is published.
    pub schema_url: &'static str,
}

impl Profile {
    /// The settings of this profile: the variables of its table that no row shared by every
    /// profile ([`crate::KEYS`]) covers.
    pub fn own_settings(&self) -> impl Iterator<Item = &'static str> {
        (self.table)()
            .iter()
            .map(|k| k.var)
            .filter(|v| !crate::KEYS.iter().any(|k| k.var == *v))
    }

    /// The profile `requested` (the value of `ADAM_PROFILE`) names among `profiles`; the first of
    /// them when it is unset or blank.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] naming the variable and the profiles there are, for any other value.
    pub fn select<'a>(
        requested: Option<&str>,
        profiles: &[&'a Profile],
    ) -> Result<&'a Profile, ConfigError> {
        let requested = requested.map(str::trim).filter(|r| !r.is_empty());
        let Some(requested) = requested else {
            return profiles.first().copied().ok_or_else(|| {
                ConfigError::new(vec![format!("{PROFILE_ENV}: there is no profile")])
            });
        };
        profiles
            .iter()
            .copied()
            .find(|p| p.name == requested)
            .ok_or_else(|| {
                let names: Vec<String> = profiles.iter().map(|p| format!("`{}`", p.name)).collect();
                ConfigError::new(vec![format!(
                    "{PROFILE_ENV} must be one of {}, got {requested:?}",
                    names.join(", ")
                )])
            })
    }

    /// The variables set in the environment (`lookup`) that belong to another of `profiles` and
    /// not to this one: in the table of the other, in neither this table nor [`AMBIENT`]. Sorted,
    /// without repeats.
    pub fn foreign_settings(
        &self,
        profiles: &[&Profile],
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Vec<&'static str> {
        let mine: Vec<&str> = (self.table)().iter().map(|k| k.var).collect();
        let mut found: Vec<&'static str> = profiles
            .iter()
            .filter(|p| p.name != self.name)
            .flat_map(|p| p.own_settings())
            .filter(|v| !mine.contains(v) && !AMBIENT.contains(v) && lookup(v).is_some())
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// [`Self::foreign_settings`] as the error the process stops with.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] with one line for each variable, naming it and the profile it belongs to.
    pub fn refuse_foreign_settings(
        &self,
        profiles: &[&Profile],
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<(), ConfigError> {
        let problems = self
            .foreign_settings(profiles, lookup)
            .into_iter()
            .map(|var| {
                let owner = profiles
                    .iter()
                    .find(|p| p.name != self.name && p.own_settings().any(|v| v == var))
                    .map_or("another", |p| p.name);
                format!(
                    "{var} is set, but it belongs to the `{owner}` profile and {PROFILE_ENV} is `{}`",
                    self.name
                )
            })
            .collect();
        ConfigError::check(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_config::Kind;
    use std::collections::HashMap;

    fn chat_table() -> &'static [Key] {
        static T: std::sync::LazyLock<Vec<Key>> = std::sync::LazyLock::new(|| {
            let mut t = crate::KEYS.to_vec();
            t.push(Key::new("a.chat", "CHAT_ONLY", Kind::Bool));
            t
        });
        &T
    }

    fn coder_table() -> &'static [Key] {
        static T: std::sync::LazyLock<Vec<Key>> = std::sync::LazyLock::new(|| {
            let mut t = crate::KEYS.to_vec();
            t.push(Key::new("b.coder", "CODER_ONLY", Kind::Bool));
            t.push(Key::new("b.git", "GIT_AUTHOR_NAME", Kind::String));
            t
        });
        &T
    }

    const CHAT: Profile = Profile {
        name: "chat",
        folder: AgentFolder::FromDir,
        tools: ToolBundle::Builtin,
        default_access_tier: None,
        table: chat_table,
        schema_url: "chat",
    };
    const CODER: Profile = Profile {
        name: "coder",
        folder: AgentFolder::Embedded,
        tools: ToolBundle::Coder,
        default_access_tier: Some("auto"),
        table: coder_table,
        schema_url: "coder",
    };

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |n| map.get(n).cloned()
    }

    #[test]
    fn unset_or_blank_is_the_first_profile() {
        let all = [&CHAT, &CODER];
        assert_eq!(Profile::select(None, &all).unwrap().name, "chat");
        assert_eq!(Profile::select(Some("  "), &all).unwrap().name, "chat");
        assert_eq!(Profile::select(Some("coder"), &all).unwrap().name, "coder");
    }

    #[test]
    fn an_unknown_name_is_a_configuration_error_naming_the_variable() {
        let e = Profile::select(Some("both"), &[&CHAT, &CODER]).unwrap_err();
        assert!(e.problems[0].starts_with("ADAM_PROFILE must be one of `chat`, `coder`"));
    }

    #[test]
    fn a_setting_of_the_other_profile_is_refused_by_name_and_never_by_value() {
        let all = [&CHAT, &CODER];
        let e = CHAT
            .refuse_foreign_settings(&all, env(&[("CODER_ONLY", "secret-value")]))
            .unwrap_err();
        assert_eq!(e.problems.len(), 1);
        assert!(e.problems[0].contains("CODER_ONLY"));
        assert!(e.problems[0].contains("`coder` profile"));
        assert!(!e.problems[0].contains("secret-value"));
        let e = CODER
            .refuse_foreign_settings(&all, env(&[("CHAT_ONLY", "x")]))
            .unwrap_err();
        assert!(e.problems[0].contains("CHAT_ONLY"));
    }

    #[test]
    fn shared_and_ambient_names_never_count() {
        let all = [&CHAT, &CODER];
        assert!(
            CHAT.refuse_foreign_settings(
                &all,
                env(&[("DATABASE_URL", "x"), ("GIT_AUTHOR_NAME", "me")])
            )
            .is_ok()
        );
        assert!(CODER.refuse_foreign_settings(&all, env(&[])).is_ok());
    }
}
