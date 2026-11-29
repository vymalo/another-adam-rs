//! Reading the configuration file when a binary starts (ADR 0099, slice C2).
//!
//! `adam-coder` and `adam-agent` build a table of [`adam_config::Key`]s (this crate's
//! [`KEYS`](crate::KEYS) and their own), take `--config <path>` off the command line, load the file
//! with the process environment over it, and hand the resulting [`Settings`] to the parsers as
//! their lookup. The load comes before the logger exists, so a problem is printed plainly to
//! standard error by the caller; no problem carries a value.

use std::ffi::OsString;

use adam_config::{Key, Layer, Loader, ProcessEnv, Settings};

use crate::{ConfigError, DEPRECATED_ALIASES};

/// The command-line flag that names the configuration file.
pub const CONFIG_FLAG: &str = "--config";

impl From<adam_config::ConfigErrors> for ConfigError {
    /// The loader's problems, one line each, in the binaries' own configuration error (class
    /// `Invalid`, exit 78). No line carries a value read from the file or a variable.
    fn from(errors: adam_config::ConfigErrors) -> Self {
        Self::new(errors.problems().iter().map(ToString::to_string).collect())
    }
}

/// Take `--config <path>` and `--config=<path>` out of `args` (the arguments after the program
/// name), wherever they stand, and answer the path and the other arguments in order.
///
/// # Errors
///
/// [`ConfigError`] when the flag has no value, is not valid UTF-8, or is given twice.
pub fn take_config_flag(
    args: impl IntoIterator<Item = OsString>,
) -> Result<(Option<String>, Vec<OsString>), ConfigError> {
    let mut path: Option<String> = None;
    let mut rest = Vec::new();
    let mut problems = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = if arg == CONFIG_FLAG {
            Some(args.next())
        } else {
            arg.to_str()
                .and_then(|a| a.strip_prefix("--config="))
                .map(|v| Some(OsString::from(v)))
        };
        let Some(value) = value else {
            rest.push(arg);
            continue;
        };
        match value.map(OsString::into_string) {
            None => problems.push("--config needs a path".to_owned()),
            Some(Err(_)) => problems.push("--config: the path is not valid UTF-8".to_owned()),
            Some(Ok(_)) if path.is_some() => problems.push("--config is given twice".to_owned()),
            Some(Ok(v)) => path = Some(v),
        }
    }
    ConfigError::check(problems)?;
    Ok((path, rest))
}

/// Load the configuration: the file `flag`, else `ADAM_CONFIG`, else `/etc/adam/adam.yaml` when it
/// exists, under the process environment, over the defaults of `table`.
///
/// # Errors
///
/// [`ConfigError`] listing every problem of the file and its references at once.
pub fn load(table: &[Key], flag: Option<&str>) -> Result<Settings, ConfigError> {
    Ok(Loader::new(table, &ProcessEnv).config_flag(flag).load()?)
}

/// The lookup the parsers read through: the configuration in force for every variable that has a
/// key, and the process environment for the deprecated aliases ([`DEPRECATED_ALIASES`]) and the
/// `env_only` names, which have none (a removed variable a binary still warns about).
pub fn lookup<'a>(
    settings: &'a Settings,
    env_only: &'a [&'a str],
) -> impl Fn(&str) -> Option<String> + Copy + 'a {
    lookup_with(settings, env_only, process_env)
}

/// [`lookup`] with the environment of the keyless names given (a map in a test).
pub fn lookup_with<'a>(
    settings: &'a Settings,
    env_only: &'a [&'a str],
    env: impl Fn(&str) -> Option<String> + Copy + 'a,
) -> impl Fn(&str) -> Option<String> + Copy + 'a {
    move |name| {
        settings.get(name).or_else(|| {
            (DEPRECATED_ALIASES.contains(&name) || env_only.contains(&name))
                .then(|| env(name))
                .flatten()
        })
    }
}

fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// One `info` line: the file in force and the keys it gave, by name and never by value (a key the
/// environment overrides is not the file's). Call it once the logger is up.
pub fn log_in_force(settings: &Settings, table: &[Key]) {
    let from_file: Vec<&str> = table
        .iter()
        .filter(|k| settings.layer(k.var) == Some(Layer::File))
        .map(|k| k.key)
        .collect();
    match settings.file() {
        Some(path) => tracing::info!(
            file = %path.display(),
            keys = settings.file_keys(),
            from_file = ?from_file,
            "configuration file read"
        ),
        None => tracing::info!("no configuration file: the environment and the defaults"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_flag_is_taken_wherever_it_stands_in_both_spellings() {
        let (path, rest) =
            take_config_flag(os(&["export", "--config", "a.yaml", "--out", "x"])).expect("a path");
        assert_eq!(path.as_deref(), Some("a.yaml"));
        assert_eq!(rest, os(&["export", "--out", "x"]));
        let (path, rest) = take_config_flag(os(&["--config=b.json", "--version"])).expect("a path");
        assert_eq!(path.as_deref(), Some("b.json"));
        assert_eq!(rest, os(&["--version"]));
        let (path, rest) = take_config_flag(os(&["--configure", "x"])).expect("no flag");
        assert_eq!((path, rest), (None, os(&["--configure", "x"])));
    }

    #[test]
    fn a_flag_without_a_value_or_twice_is_a_problem() {
        for args in [
            &["--config"][..],
            &["--config", "a.yaml", "--config=b.yaml"][..],
        ] {
            let e = take_config_flag(os(args)).unwrap_err();
            assert_eq!(e.problems.len(), 1, "{args:?}: {e}");
        }
    }
}
