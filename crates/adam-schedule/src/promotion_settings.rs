//! `MEMORY_PROMOTION*`: how a deployment configures the promotion pass (ADR 0096 decision 7).
//!
//! The settings are read once, at startup, by the binaries that run it. Nothing here fails: a bad
//! value is a line in `problems`, which the binaries turn into a configuration error (exit 78), the
//! way every other variable is read (`adam_service::parse_memory_url`). The pass is **off by
//! default**, and a deployment that asks for it without what it needs is refused, never run as a
//! silent no-op (ADR 0081 decision 12).

use std::time::Duration;

use adam_agent_fs::{Cron, parse_after};
use secrecy::{ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};

/// The variable that selects the pass: `off`, `builtin` or `a2a`.
pub const MEMORY_PROMOTION_ENV: &str = "MEMORY_PROMOTION";
/// The variable that holds the pass's cron expression.
pub const MEMORY_PROMOTION_SCHEDULE_ENV: &str = "MEMORY_PROMOTION_SCHEDULE";
/// The variable that holds the delegate's A2A endpoint (`a2a` only).
pub const MEMORY_PROMOTION_URL_ENV: &str = "MEMORY_PROMOTION_URL";
/// The variable that holds the delegate's bearer token (`a2a` only): a secret, from a secret.
pub const MEMORY_PROMOTION_TOKEN_ENV: &str = "MEMORY_PROMOTION_TOKEN";
/// The variable that holds how long one pass may take.
pub const MEMORY_PROMOTION_TIMEOUT_ENV: &str = "MEMORY_PROMOTION_TIMEOUT";
/// The variable that holds the secret the L1 scope labels are keyed with (optional).
pub const MEMORY_PROMOTION_LABEL_KEY_ENV: &str = "MEMORY_PROMOTION_LABEL_KEY";

/// The default schedule: every six hours (the owner, 2026-11-29).
pub const DEFAULT_SCHEDULE: &str = "0 */6 * * *";
/// The default time one pass may take: ten minutes.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Which adapter does the pass. `Off` is the default and is not a value of
/// [`PromotionSettings`]: a deployment that did not ask has `None`.
#[derive(Clone)]
#[non_exhaustive]
pub enum PromotionMode {
    /// [`BuiltinPass`](adam_memory::BuiltinPass): the process judges with its own reviewer.
    Builtin,
    /// A delegate over A2A judges (ADR 0096 decision 5). Its token is never in `Debug` output.
    A2a {
        /// The delegate's endpoint: `https`, or `http` on a loopback host.
        url: String,
        /// Its bearer token.
        token: SecretString,
    },
}

impl std::fmt::Debug for PromotionMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Builtin => f.write_str("Builtin"),
            // The URL may carry a credential in a query: never in a log, as `MemoryStore`'s.
            Self::A2a { .. } => f.write_str("A2a { url: <url>, token: <secret> }"),
        }
    }
}

/// What a deployment asked of the promotion pass.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PromotionSettings {
    /// The adapter.
    pub mode: PromotionMode,
    /// A five-field cron expression, evaluated in UTC.
    pub schedule: String,
    /// How long one pass may take before it is abandoned (the schedule tries again at its next
    /// due time).
    pub timeout: Duration,
    /// The secret L1 scope labels are keyed with, when the deployment names one.
    label_key: Option<SecretString>,
}

impl PromotionSettings {
    /// The bytes the L1 scope labels are keyed with ([`adam_memory::l1_label`]): the explicit
    /// `MEMORY_PROMOTION_LABEL_KEY`, else a key derived from `MEMORY_PROMOTION_TOKEN` (a delegate
    /// cannot undo the hash with a key it never sees: the token authenticates *to* it, and the
    /// derivation is one-way), else, for the built-in pass whose labels never leave L2, a fixed
    /// domain tag. Rotating the token or the key files new evidence under new labels.
    #[must_use]
    pub fn label_key(&self) -> Vec<u8> {
        let mut hash = Sha256::new();
        hash.update(b"adam.promotion.label-key/v1\0");
        match (&self.label_key, &self.mode) {
            (Some(key), _) => return key.expose_secret().as_bytes().to_vec(),
            (None, PromotionMode::A2a { token, .. }) => hash.update(token.expose_secret()),
            (None, PromotionMode::Builtin) => {}
        }
        hash.finalize().to_vec()
    }

    /// Why this build cannot run the configured pass yet (ADR 0096 slice P2): the schedule is built
    /// and the configuration is checked, but the adapters are not. A binary refuses to start with
    /// this text (exit 78) rather than serve with the pass silently off.
    #[must_use]
    pub fn unbuilt(&self) -> String {
        match self.mode {
            PromotionMode::Builtin => format!(
                "{MEMORY_PROMOTION_ENV}=builtin is configured, but this build has no durable \
                 evidence store or reviewer for the built-in pass yet (ADR 0093 and 0081 M8): \
                 unset {MEMORY_PROMOTION_ENV} or set it to `off`"
            ),
            PromotionMode::A2a { .. } => format!(
                "{MEMORY_PROMOTION_ENV}=a2a is configured, but this build has no durable evidence \
                 store to give the A2A delegate its candidates yet (ADR 0093): unset \
                 {MEMORY_PROMOTION_ENV} or set it to `off`"
            ),
        }
    }
}

/// Read the `MEMORY_PROMOTION*` variables. `get` counts a blank value as unset. `l2` and `l1` say
/// whether the deployment named an L2 (`MEMORY_URL`) and has an L1 (on by default, with a folder of
/// its own, unless `SI_MEMORY=off`), which the pass needs. `None` is `off`, the default, and also what a deployment that asked for something
/// invalid gets (the problem is in `problems`).
///
/// With the pass off, no other `MEMORY_PROMOTION*` variable is read or checked.
pub fn parse_promotion(
    get: &impl Fn(&str) -> Option<String>,
    l2: bool,
    l1: bool,
    problems: &mut Vec<String>,
) -> Option<PromotionSettings> {
    let mode = get(MEMORY_PROMOTION_ENV).map(|raw| raw.trim().to_ascii_lowercase());
    let before = problems.len();
    let mode = match mode.as_deref() {
        None | Some("off") => return None,
        Some("builtin") => "builtin",
        Some("a2a") => "a2a",
        Some(other) => {
            problems.push(format!(
                "{MEMORY_PROMOTION_ENV} must be `off`, `builtin` or `a2a`, got {other:?}"
            ));
            return None;
        }
    };
    if !l2 {
        problems.push(format!(
            "{MEMORY_PROMOTION_ENV}={mode} needs an L2: set MEMORY_URL (or unset {MEMORY_PROMOTION_ENV})"
        ));
    }
    if !l1 {
        problems.push(format!(
            "{MEMORY_PROMOTION_ENV}={mode} needs an L1, and SI_MEMORY=off turns it off: unset SI_MEMORY (or unset {MEMORY_PROMOTION_ENV})"
        ));
    }

    let schedule =
        get(MEMORY_PROMOTION_SCHEDULE_ENV).unwrap_or_else(|| DEFAULT_SCHEDULE.to_owned());
    let schedule = schedule.trim().to_owned();
    if let Err(e) = Cron::parse(&schedule) {
        problems.push(format!(
            "{MEMORY_PROMOTION_SCHEDULE_ENV} {schedule:?} {e} (five fields: minute hour day month weekday)"
        ));
    }
    let timeout = match get(MEMORY_PROMOTION_TIMEOUT_ENV) {
        None => DEFAULT_TIMEOUT,
        Some(raw) => parse_after(raw.trim()).unwrap_or_else(|e| {
            problems.push(format!("{MEMORY_PROMOTION_TIMEOUT_ENV} {raw:?} {e}"));
            DEFAULT_TIMEOUT
        }),
    };
    let label_key = get(MEMORY_PROMOTION_LABEL_KEY_ENV).map(SecretString::from);

    let mode = if mode == "a2a" {
        let url = get(MEMORY_PROMOTION_URL_ENV);
        let token = get(MEMORY_PROMOTION_TOKEN_ENV);
        match &url {
            None => problems.push(format!(
                "{MEMORY_PROMOTION_ENV}=a2a needs {MEMORY_PROMOTION_URL_ENV}, the delegate's A2A endpoint"
            )),
            Some(url) => {
                if let Err(why) = check_url(url.trim()) {
                    problems.push(format!("{MEMORY_PROMOTION_URL_ENV} {why}"));
                }
            }
        }
        if token.is_none() {
            problems.push(format!(
                "{MEMORY_PROMOTION_ENV}=a2a needs {MEMORY_PROMOTION_TOKEN_ENV}: no token means no \
                 delegation (a secret: the variable, or `${{VAR}}` or `${{file:/path}}` in the settings file, \
                 never a literal)"
            ));
        }
        PromotionMode::A2a {
            url: url.unwrap_or_default().trim().to_owned(),
            token: SecretString::from(token.unwrap_or_default()),
        }
    } else {
        // Variables of the other mode are a mistake worth naming: a delegate the deployment thinks
        // is judging while the process judges itself.
        for name in [MEMORY_PROMOTION_URL_ENV, MEMORY_PROMOTION_TOKEN_ENV] {
            if get(name).is_some() {
                problems.push(format!(
                    "{name} is set but {MEMORY_PROMOTION_ENV}={mode}: it is read by `a2a` only"
                ));
            }
        }
        PromotionMode::Builtin
    };

    (problems.len() == before).then_some(PromotionSettings {
        mode,
        schedule,
        timeout,
        label_key,
    })
}

/// `https`, or `http` on a loopback host (a dev stack); no credentials in the URL.
fn check_url(url: &str) -> Result<(), String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "must be an `https://` URL (or `http://` on a loopback host)".to_owned())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err("names no host".to_owned());
    }
    if authority.contains('@') {
        return Err("must not carry credentials: the token is MEMORY_PROMOTION_TOKEN".to_owned());
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" if matches!(host, "localhost" | "127.0.0.1" | "::1") => Ok(()),
        "http" => {
            Err("must be `https`: plain `http` is allowed only on a loopback host".to_owned())
        }
        _ => Err("must be an `https://` URL (or `http://` on a loopback host)".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use std::collections::BTreeMap;

    use super::*;

    fn read(vars: &[(&str, &str)], l2: bool, l1: bool) -> (Option<PromotionSettings>, Vec<String>) {
        let map: BTreeMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let get = |name: &str| map.get(name).cloned().filter(|v| !v.trim().is_empty());
        let mut problems = Vec::new();
        let settings = parse_promotion(&get, l2, l1, &mut problems);
        (settings, problems)
    }

    /// Off is the default, for unset, blank and `off`, and nothing else is read then.
    #[test]
    fn off_is_the_default_and_reads_nothing_else() {
        for vars in [
            vec![],
            vec![(MEMORY_PROMOTION_ENV, "")],
            vec![(MEMORY_PROMOTION_ENV, "off")],
            vec![
                (MEMORY_PROMOTION_ENV, "OFF"),
                (MEMORY_PROMOTION_SCHEDULE_ENV, "nonsense"),
            ],
        ] {
            let (settings, problems) = read(&vars, false, false);
            assert!(
                settings.is_none() && problems.is_empty(),
                "{vars:?}: {problems:?}"
            );
        }
    }

    #[test]
    fn an_unknown_mode_is_a_problem() {
        let (settings, problems) = read(&[(MEMORY_PROMOTION_ENV, "sometimes")], true, true);
        assert!(settings.is_none());
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].contains("MEMORY_PROMOTION must be"),
            "{problems:?}"
        );
    }

    #[test]
    fn the_pass_needs_l2_and_l1() {
        for mode in ["builtin", "a2a"] {
            let vars = [
                (MEMORY_PROMOTION_ENV, mode),
                (MEMORY_PROMOTION_URL_ENV, "https://judge.example"),
                (MEMORY_PROMOTION_TOKEN_ENV, "s3cret-token"),
            ];
            let (settings, problems) = read(&vars, false, true);
            assert!(settings.is_none(), "{mode}");
            assert!(
                problems.iter().any(|p| p.contains("needs an L2")),
                "{problems:?}"
            );
            let (settings, problems) = read(&vars, true, false);
            assert!(settings.is_none(), "{mode}");
            assert!(
                problems.iter().any(|p| p.contains("needs an L1")),
                "{problems:?}"
            );
        }
    }

    #[test]
    fn builtin_has_the_documented_defaults() {
        let (settings, problems) = read(&[(MEMORY_PROMOTION_ENV, "builtin")], true, true);
        assert!(problems.is_empty(), "{problems:?}");
        let settings = settings.unwrap();
        assert!(matches!(settings.mode, PromotionMode::Builtin));
        assert_eq!(settings.schedule, "0 */6 * * *");
        assert_eq!(settings.timeout, Duration::from_secs(600));
    }

    #[test]
    fn a_schedule_and_a_timeout_are_checked() {
        let (settings, problems) = read(
            &[
                (MEMORY_PROMOTION_ENV, "builtin"),
                (MEMORY_PROMOTION_SCHEDULE_ENV, "0 3 * * *"),
                (MEMORY_PROMOTION_TIMEOUT_ENV, "1h30m"),
            ],
            true,
            true,
        );
        assert!(problems.is_empty(), "{problems:?}");
        let settings = settings.unwrap();
        assert_eq!(settings.schedule, "0 3 * * *");
        assert_eq!(settings.timeout, Duration::from_secs(5400));

        let (settings, problems) = read(
            &[
                (MEMORY_PROMOTION_ENV, "builtin"),
                (MEMORY_PROMOTION_SCHEDULE_ENV, "every day"),
                (MEMORY_PROMOTION_TIMEOUT_ENV, "soon"),
            ],
            true,
            true,
        );
        assert!(settings.is_none());
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("MEMORY_PROMOTION_SCHEDULE"));
        assert!(problems[1].starts_with("MEMORY_PROMOTION_TIMEOUT"));
    }

    /// `a2a` without a URL or without a token is refused, and the problems never hold the token.
    #[test]
    fn a2a_needs_a_url_and_a_token() {
        let (settings, problems) = read(&[(MEMORY_PROMOTION_ENV, "a2a")], true, true);
        assert!(settings.is_none());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("needs MEMORY_PROMOTION_URL")),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("needs MEMORY_PROMOTION_TOKEN")),
            "{problems:?}"
        );

        let (settings, problems) = read(
            &[
                (MEMORY_PROMOTION_ENV, "a2a"),
                (MEMORY_PROMOTION_URL_ENV, "https://judge.example/a2a"),
            ],
            true,
            true,
        );
        assert!(settings.is_none() && problems.len() == 1, "{problems:?}");

        let (settings, problems) = read(
            &[
                (MEMORY_PROMOTION_ENV, "a2a"),
                (MEMORY_PROMOTION_TOKEN_ENV, "s3cret-token"),
            ],
            true,
            true,
        );
        assert!(settings.is_none() && problems.len() == 1, "{problems:?}");
        assert!(problems.iter().all(|p| !p.contains("s3cret-token")));
    }

    #[test]
    fn the_url_is_https_or_loopback() {
        for (url, ok) in [
            ("https://judge.example/a2a", true),
            ("http://localhost:8080", true),
            ("http://127.0.0.1:9000/a2a", true),
            ("http://[::1]:9000", true),
            ("http://judge.example", false),
            ("http://localhost.evil.example", false),
            ("ftp://judge.example", false),
            ("judge.example", false),
            ("https://", false),
            ("https://user:pw@judge.example", false),
        ] {
            let (settings, problems) = read(
                &[
                    (MEMORY_PROMOTION_ENV, "a2a"),
                    (MEMORY_PROMOTION_URL_ENV, url),
                    (MEMORY_PROMOTION_TOKEN_ENV, "s3cret-token"),
                ],
                true,
                true,
            );
            assert_eq!(settings.is_some(), ok, "{url}: {problems:?}");
            assert!(
                problems
                    .iter()
                    .all(|p| !p.contains("pw@") && !p.contains("s3cret-token")),
                "{problems:?}"
            );
        }
    }

    #[test]
    fn a_delegate_variable_with_builtin_is_a_problem() {
        let (settings, problems) = read(
            &[
                (MEMORY_PROMOTION_ENV, "builtin"),
                (MEMORY_PROMOTION_URL_ENV, "https://judge.example"),
            ],
            true,
            true,
        );
        assert!(settings.is_none());
        assert!(problems[0].contains("read by `a2a` only"), "{problems:?}");
    }

    #[test]
    fn debug_shows_no_token_and_no_url() {
        let (settings, _) = read(
            &[
                (MEMORY_PROMOTION_ENV, "a2a"),
                (MEMORY_PROMOTION_URL_ENV, "https://judge.example/a2a?k=1"),
                (MEMORY_PROMOTION_TOKEN_ENV, "s3cret-token"),
                (MEMORY_PROMOTION_LABEL_KEY_ENV, "label-secret"),
            ],
            true,
            true,
        );
        let shown = format!("{:?}", settings.unwrap());
        for secret in ["s3cret-token", "judge.example", "label-secret"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }

    /// The label key is the explicit one, else derived from the token, else a fixed tag, and the
    /// token itself is never the key.
    #[test]
    fn the_label_key_is_explicit_or_derived() {
        let a2a = |token: &str, key: Option<&str>| {
            let mut vars = vec![
                (MEMORY_PROMOTION_ENV, "a2a"),
                (MEMORY_PROMOTION_URL_ENV, "https://judge.example"),
                (MEMORY_PROMOTION_TOKEN_ENV, token),
            ];
            if let Some(key) = key {
                vars.push((MEMORY_PROMOTION_LABEL_KEY_ENV, key));
            }
            read(&vars, true, true).0.unwrap().label_key()
        };
        assert_eq!(a2a("tok-1", Some("K")), b"K");
        assert_ne!(a2a("tok-1", None), a2a("tok-2", None));
        assert_ne!(a2a("tok-1", None), b"tok-1");
        assert_eq!(a2a("tok-1", None).len(), 32);
        let builtin = read(&[(MEMORY_PROMOTION_ENV, "builtin")], true, true)
            .0
            .unwrap();
        assert_eq!(builtin.label_key().len(), 32);
        assert_ne!(builtin.label_key(), a2a("tok-1", None));
    }

    #[test]
    fn the_unbuilt_reason_names_the_variable_and_no_secret() {
        let builtin = read(&[(MEMORY_PROMOTION_ENV, "builtin")], true, true)
            .0
            .unwrap();
        assert!(builtin.unbuilt().contains("MEMORY_PROMOTION=builtin"));
        let a2a = read(
            &[
                (MEMORY_PROMOTION_ENV, "a2a"),
                (MEMORY_PROMOTION_URL_ENV, "https://judge.example"),
                (MEMORY_PROMOTION_TOKEN_ENV, "s3cret-token"),
            ],
            true,
            true,
        )
        .0
        .unwrap();
        assert!(
            a2a.unbuilt().contains("no durable evidence store")
                && !a2a.unbuilt().contains("s3cret"),
            "{}",
            a2a.unbuilt()
        );
    }
}
