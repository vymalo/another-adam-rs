//! The model that judges a promotion of the built-in pass (ADR 0096), configured apart from the
//! deployment's own: `MEMORY_PROMOTION_REVIEWER_*`.
//!
//! The owner's rule is that a reviewer is another configurable agent or model, with its own
//! configuration. So `builtin` takes a model of its own (an alias, a gateway, a key, a wire) and
//! asks the **deployment's model only when none is configured**. The four variables are all or
//! nothing: a reviewer model with no gateway of its own is a startup error, never the deployment's
//! gateway and key lent to another alias. The other delegate, an A2A agent, is `MEMORY_PROMOTION=a2a`
//! and takes none of them.
//!
//! The variables map onto [`ModelConfig`]'s own reading (`MODEL`, `MODEL_BASE_URL`,
//! `MODEL_API_KEY`, `MODEL_WIRE`), so the reviewer's client is built, and refused, exactly as the
//! deployment's is. Every other `MODEL_*` setting keeps its default for the reviewer.

use adam_model::DynModel;

use crate::{ModelConfig, OpenAiConfigError};

/// The reviewer's model alias. Setting it is what configures a reviewer model.
pub const REVIEWER_MODEL_ENV: &str = "MEMORY_PROMOTION_REVIEWER_MODEL";
/// The reviewer's gateway, with its `/v1` prefix.
pub const REVIEWER_BASE_URL_ENV: &str = "MEMORY_PROMOTION_REVIEWER_BASE_URL";
/// The reviewer's bearer token; may be set empty for a gateway without auth.
pub const REVIEWER_API_KEY_ENV: &str = "MEMORY_PROMOTION_REVIEWER_API_KEY";
/// The reviewer's wire: `responses` (the default) or `chat`.
pub const REVIEWER_WIRE_ENV: &str = "MEMORY_PROMOTION_REVIEWER_WIRE";

const ALL: [&str; 4] = [
    REVIEWER_MODEL_ENV,
    REVIEWER_BASE_URL_ENV,
    REVIEWER_API_KEY_ENV,
    REVIEWER_WIRE_ENV,
];

/// Read the reviewer's model. `lookup` counts a blank value as set (the key may be empty), so the
/// caller passes the raw lookup. The pass's mode is read from `MEMORY_PROMOTION` here (`builtin`,
/// `a2a`; `off`, unset or an unknown word, which `parse_promotion` refuses itself, read nothing).
///
/// * `None` with nothing set: the reviewer uses the deployment's model.
/// * With `MEMORY_PROMOTION_REVIEWER_MODEL` set: the model of its own, with the gateway and the key
///   required beside it.
/// * A reviewer variable beside `a2a` is a problem: the delegate judges there.
///
/// A problem is added to `problems`; nothing here fails.
pub fn parse_reviewer_model(
    lookup: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<ModelConfig> {
    let mode = lookup("MEMORY_PROMOTION").map(|raw| raw.trim().to_ascii_lowercase());
    let builtin = match mode.as_deref() {
        Some("builtin") => true,
        Some("a2a") => false,
        _ => return None,
    };
    let set = |name: &str| lookup(name).is_some_and(|value| !value.trim().is_empty());
    if !builtin {
        for name in ALL {
            if lookup(name).is_some() {
                problems.push(format!(
                    "{name} is for MEMORY_PROMOTION=builtin: with a2a the delegate judges"
                ));
            }
        }
        return None;
    }
    if !set(REVIEWER_MODEL_ENV) {
        for name in [
            REVIEWER_BASE_URL_ENV,
            REVIEWER_API_KEY_ENV,
            REVIEWER_WIRE_ENV,
        ] {
            if lookup(name).is_some() {
                problems.push(format!(
                    "{name} needs {REVIEWER_MODEL_ENV}: the reviewer's model is configured by its alias"
                ));
            }
        }
        return None;
    }
    // The names `ModelConfig::parse` reads, answered from the reviewer's own variables, and nothing
    // else: the deployment's gateway and key are never lent to the reviewer.
    let mapped = |name: &str| match name {
        "MODEL" => lookup(REVIEWER_MODEL_ENV),
        "MODEL_BASE_URL" => lookup(REVIEWER_BASE_URL_ENV),
        "MODEL_API_KEY" => lookup(REVIEWER_API_KEY_ENV),
        "MODEL_WIRE" => lookup(REVIEWER_WIRE_ENV),
        _ => None,
    };
    let before = problems.len();
    let config = ModelConfig::parse(&mapped, problems);
    // `ModelConfig::parse` names its own variables at the head of a problem; say the reviewer's.
    for problem in &mut problems[before..] {
        let head = problem.split(' ').next().unwrap_or_default();
        let renamed = match head {
            "MODEL" => REVIEWER_MODEL_ENV,
            "MODEL_BASE_URL" => REVIEWER_BASE_URL_ENV,
            "MODEL_API_KEY" => REVIEWER_API_KEY_ENV,
            "MODEL_WIRE" => REVIEWER_WIRE_ENV,
            _ => continue,
        };
        *problem = format!("{renamed}{}", &problem[head.len()..]);
    }
    Some(config)
}

/// The model the built-in reviewer asks and the alias it asks it under: the reviewer's own when one
/// is configured, else the deployment's.
///
/// # Errors
///
/// [`OpenAiConfigError`] when the reviewer's gateway is not an absolute http(s) URL or its key
/// cannot be a header value (the deployment exits 78).
pub fn reviewer_model(
    configured: Option<&ModelConfig>,
    deployment: &DynModel,
    deployment_alias: &str,
) -> Result<(DynModel, String), OpenAiConfigError> {
    match configured {
        Some(config) => Ok((config.client()?, config.alias.clone())),
        None => Ok((deployment.clone(), deployment_alias.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use adam_model::MockModel;

    use super::*;

    fn read(vars: &[(&str, &str)], builtin: bool) -> (Option<ModelConfig>, Vec<String>) {
        let mut vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        vars.insert(
            "MEMORY_PROMOTION".to_owned(),
            if builtin { "builtin" } else { "a2a" }.to_owned(),
        );
        let mut problems = Vec::new();
        let config = parse_reviewer_model(&|name| vars.get(name).cloned(), &mut problems);
        (config, problems)
    }

    #[test]
    fn with_the_pass_off_nothing_is_read() {
        let mut problems = Vec::new();
        let vars = [(REVIEWER_MODEL_ENV, "judge-large")];
        let lookup = |name: &str| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        };
        assert!(parse_reviewer_model(&lookup, &mut problems).is_none());
        assert!(problems.is_empty());
    }

    #[test]
    fn nothing_set_means_the_deployments_model() {
        let (config, problems) = read(&[], true);
        assert!(config.is_none() && problems.is_empty(), "{problems:?}");
        // A blank alias is unset too, and a blank gateway beside it is as if absent.
        let (config, problems) = read(&[(REVIEWER_MODEL_ENV, "  ")], true);
        assert!(config.is_none() && problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_reviewer_model_takes_its_own_gateway_and_key() {
        let (config, problems) = read(
            &[
                (REVIEWER_MODEL_ENV, "judge-large"),
                (REVIEWER_BASE_URL_ENV, "https://judge.example/v1"),
                (REVIEWER_API_KEY_ENV, "judge-key"),
            ],
            true,
        );
        assert!(problems.is_empty(), "{problems:?}");
        let config = config.expect("a reviewer model");
        assert_eq!(config.alias, "judge-large");
        assert_eq!(config.base_url, "https://judge.example/v1");
        assert!(config.client().is_ok());
        // Its key may be empty, for a gateway without auth.
        let (config, problems) = read(
            &[
                (REVIEWER_MODEL_ENV, "judge-large"),
                (REVIEWER_BASE_URL_ENV, "http://127.0.0.1:9/v1"),
                (REVIEWER_API_KEY_ENV, ""),
                (REVIEWER_WIRE_ENV, "chat"),
            ],
            true,
        );
        assert!(config.is_some() && problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_reviewer_model_with_no_gateway_or_key_of_its_own_is_refused() {
        let (_, problems) = read(&[(REVIEWER_MODEL_ENV, "judge-large")], true);
        assert!(
            problems.iter().any(|p| p.contains(REVIEWER_BASE_URL_ENV)),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains(REVIEWER_API_KEY_ENV)),
            "{problems:?}"
        );
        // The deployment's own variables are never read for it.
        assert!(
            problems.iter().all(|p| !p.starts_with("MODEL")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_setting_without_its_alias_and_any_setting_beside_a2a_is_refused() {
        let (config, problems) = read(&[(REVIEWER_BASE_URL_ENV, "https://judge.example/v1")], true);
        assert!(config.is_none());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("needs MEMORY_PROMOTION_REVIEWER_MODEL")),
            "{problems:?}"
        );
        let (config, problems) = read(&[(REVIEWER_MODEL_ENV, "judge-large")], false);
        assert!(config.is_none());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("with a2a the delegate judges")),
            "{problems:?}"
        );
    }

    #[test]
    fn the_deployments_model_is_asked_only_when_no_reviewer_is_configured() {
        let deployment: DynModel = Arc::new(MockModel::new());
        let (model, alias) = reviewer_model(None, &deployment, "deployment-alias").unwrap();
        assert!(Arc::ptr_eq(&model, &deployment));
        assert_eq!(alias, "deployment-alias");

        let (config, _) = read(
            &[
                (REVIEWER_MODEL_ENV, "judge-large"),
                (REVIEWER_BASE_URL_ENV, "https://judge.example/v1"),
                (REVIEWER_API_KEY_ENV, "k"),
            ],
            true,
        );
        let (model, alias) =
            reviewer_model(config.as_ref(), &deployment, "deployment-alias").unwrap();
        assert!(
            !Arc::ptr_eq(&model, &deployment),
            "the reviewer has a client of its own"
        );
        assert_eq!(alias, "judge-large");
    }
}
