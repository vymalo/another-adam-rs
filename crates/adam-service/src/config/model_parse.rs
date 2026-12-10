//! The parsers of the `MODEL*` variables.

use super::*;

/// `MODEL_WIRE` (ADR 0097): `responses` (also unset), `chat` or `anthropic`; anything else is not a
/// wire and is a startup problem, never a silent fallback.
pub(super) fn parse_wire(raw: &Option<String>, problems: &mut Vec<String>) -> Wire {
    match raw.as_deref().map(str::trim) {
        None | Some("responses") => Wire::Responses,
        Some("chat") => Wire::Chat,
        Some("anthropic") => Wire::Anthropic,
        Some(_) => {
            problems.push("MODEL_WIRE must be `responses`, `chat` or `anthropic`".into());
            Wire::Responses
        }
    }
}

/// `MODEL_ANTHROPIC_AUTH` (`x-api-key`, the default, or `bearer`) and `MODEL_ANTHROPIC_VERSION`
/// (the `anthropic-version` header, [`adam_model_anthropic::DEFAULT_VERSION`] by default): they
/// belong to the Messages wire, so on another one a value is a startup problem, never ignored.
pub(super) fn parse_anthropic(
    get: &impl Fn(&str) -> Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> (AuthStyle, String) {
    let auth = get("MODEL_ANTHROPIC_AUTH");
    let version = get("MODEL_ANTHROPIC_VERSION");
    if wire != Wire::Anthropic {
        for (name, value) in [
            ("MODEL_ANTHROPIC_AUTH", &auth),
            ("MODEL_ANTHROPIC_VERSION", &version),
        ] {
            if value.is_some() {
                problems.push(format!(
                    "{name} only fits MODEL_WIRE=anthropic: unset it or set MODEL_WIRE=anthropic"
                ));
            }
        }
        return (
            AuthStyle::ApiKey,
            adam_model_anthropic::DEFAULT_VERSION.into(),
        );
    }
    let auth = match auth.as_deref() {
        None | Some("x-api-key") => AuthStyle::ApiKey,
        Some("bearer") => AuthStyle::Bearer,
        Some(_) => {
            problems.push("MODEL_ANTHROPIC_AUTH must be `x-api-key` or `bearer`".into());
            AuthStyle::ApiKey
        }
    };
    let version = match version {
        None => adam_model_anthropic::DEFAULT_VERSION.to_owned(),
        Some(v)
            if v.len() <= 32
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') =>
        {
            v
        }
        Some(_) => {
            problems
                .push("MODEL_ANTHROPIC_VERSION must be a version word such as `2023-06-01`".into());
            adam_model_anthropic::DEFAULT_VERSION.to_owned()
        }
    };
    (auth, version)
}

/// What a profile says that only fits the chat wire: `thinking_budget` is a chat gateway's
/// `thinking` member, which Responses has no place for. The two effort-shaped words stay, because
/// a profile cannot declare its levels without one; on Responses the level is `reasoning.effort`
/// whichever it names.
pub(super) fn wire_refuses_profile_shapes(
    wire: Wire,
    profiles: &ModelProfiles,
    problems: &mut Vec<String>,
) {
    // The Messages wire has `thinking` with a budget of its own: the shape is that wire's.
    if wire != Wire::Responses {
        return;
    }
    for (model, profile) in &profiles.profiles {
        if profile.reasoning_wire == Some(ReasoningWire::ThinkingBudget) {
            problems.push(format!(
                "MODEL_ALIASES_FILE: the profile of {model:?} names the `thinking_budget` reasoning wire, which only fits MODEL_WIRE=chat: use `reasoning_effort` or set MODEL_WIRE=chat"
            ));
        }
    }
}

/// `MODEL_AUTH` and, with `device`, `MODEL_OAUTH_ISSUER`, `MODEL_OAUTH_CLIENT_ID` and
/// `MODEL_OAUTH_SCOPE`: whether `device` was chosen, and its provider (`None` for `key`, the
/// default, or when a setting has a problem). Each problem is added; nothing is sent.
pub(super) fn parse_device_grant(
    lookup: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> (bool, Option<DeviceGrant>) {
    match not_blank(lookup, "MODEL_AUTH")
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("key" | "injector" | "leaf") => return (false, None),
        Some("device") => {}
        Some(_) => {
            problems.push("MODEL_AUTH must be `key`, `device`, `injector` or `leaf`".into());
            return (false, None);
        }
    }
    let mut required = |name: &str| {
        let value = not_blank(lookup, name);
        if value.is_none() {
            problems.push(format!("{name} is required with MODEL_AUTH=device"));
        }
        value
    };
    let issuer = required("MODEL_OAUTH_ISSUER");
    let client_id = required("MODEL_OAUTH_CLIENT_ID");
    let (Some(issuer), Some(client_id)) = (issuer, client_id) else {
        return (true, None);
    };
    let mut settings = DeviceGrantSettings::new(issuer, client_id);
    if let Some(scope) = not_blank(lookup, "MODEL_OAUTH_SCOPE") {
        settings.scope = scope;
    }
    let grant = match DeviceGrant::new(settings, std::sync::Arc::new(LogPrompt)) {
        Ok(grant) => Some(grant),
        Err(OAuthConfigError::InvalidIssuer(_)) => {
            problems.push(
                "MODEL_OAUTH_ISSUER must be an absolute https URL (http only on a loopback address)".into(),
            );
            None
        }
        Err(e) => {
            problems.push(format!("MODEL_AUTH=device: {e}"));
            None
        }
    };
    (true, grant)
}

/// Whether the model calls are signed with the process's own leaf (ADR 0109 decision 5): `MODEL_AUTH=leaf`, and
/// the default when `MODEL_AUTH` is unset and a leaf source is set (`LEAF_SOURCE` is not `none`).
pub(super) fn is_leaf(lookup: &impl Fn(&str) -> Option<String>) -> bool {
    match not_blank(lookup, "MODEL_AUTH") {
        Some(auth) => auth.eq_ignore_ascii_case("leaf"),
        None => not_blank(lookup, "LEAF_SOURCE").is_some_and(|s| !s.eq_ignore_ascii_case("none")),
    }
}

/// Whether `MODEL_AUTH` is `injector` (ADR 0067).
pub(super) fn is_injector(lookup: &impl Fn(&str) -> Option<String>) -> bool {
    not_blank(lookup, "MODEL_AUTH").is_some_and(|auth| auth.eq_ignore_ascii_case("injector"))
}

/// Push `message` once: the service's and the model's checks both run on a worker.
pub(super) fn push_once(problems: &mut Vec<String>, message: String) {
    if !problems.contains(&message) {
        problems.push(message);
    }
}

/// A retired signing variable (the model-call signing of ADR 0104, the owner's decision of
/// 2026-12-03: adam signs no model call, the person's envelope and its binding travel with it) that
/// is set (not blank) is a startup error naming it, never an ignored one: a deployment that
/// believes its calls are signed would send them without.
pub(super) fn check_retired_settings(
    lookup: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) {
    let retired = crate::keys::DEPRECATED_ALIASES.iter().filter(|name| {
        crate::keys::RETIRED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    });
    for var in retired {
        if not_blank(lookup, var).is_some() {
            push_once(
                problems,
                format!(
                    "{var} is set, but adam no longer signs model calls (ADR 0104): the person's \
                     envelope and its binding travel with each call, and the process signs with its own \
                     leaf (MODEL_AUTH=leaf, ADR 0109). Unset {var}"
                ),
            );
        }
    }
}

/// `MODEL_CA_FILE`: the certificates of the PEM file it names, `None` when unset. A file that
/// cannot be read, is not PEM or holds no certificate the TLS backend accepts is a problem.
pub(super) fn parse_ca_file(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<ExtraRoots> {
    let raw = get("MODEL_CA_FILE")?;
    let path = std::path::PathBuf::from(raw.trim());
    match ExtraRoots::read(&path) {
        Ok(roots) => Some(roots),
        Err(e) => {
            problems.push(format!(
                "MODEL_CA_FILE {:?}: {e}",
                path.display().to_string()
            ));
            None
        }
    }
}

/// The words of a `MODEL_*_MODALITIES` value: a comma-separated list of `text` and `image`, which
/// must hold `text`. `None`, with a problem, for anything else.
pub(super) fn parse_modalities(
    name: &str,
    raw: &str,
    problems: &mut Vec<String>,
) -> Option<Vec<String>> {
    let words: Vec<String> = raw
        .split(',')
        .map(|w| w.trim().to_ascii_lowercase())
        .collect();
    if words
        .iter()
        .any(|w| !matches!(w.as_str(), "text" | "image"))
        || words.is_empty()
    {
        problems.push(format!("{name} must be `text` or `text,image`"));
        return None;
    }
    if !words.iter().any(|w| w == "text") {
        problems.push(format!("{name} must include `text`"));
        return None;
    }
    Some(words)
}

/// `MODEL_INPUT_MODALITIES`, the `MODEL_IMAGE_*` limits and `MODEL_OUTPUT_MODALITIES`: the limits
/// when the model sees images, `None` for text only. An image variable set while the model is text
/// only is a problem that names it, so a deployer is never silently ignored; so is `image` in
/// `MODEL_OUTPUT_MODALITIES`.
pub(super) fn parse_images(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<ImageLimits> {
    if let Some(raw) = get("MODEL_OUTPUT_MODALITIES")
        && let Some(words) = parse_modalities("MODEL_OUTPUT_MODALITIES", &raw, problems)
        && words.iter().any(|w| w == "image")
    {
        problems.push(
            "MODEL_OUTPUT_MODALITIES: `image` is not built for any provider yet; an image is made by an MCP server"
                .into(),
        );
    }
    let sees = match get("MODEL_INPUT_MODALITIES") {
        None => false,
        Some(raw) => parse_modalities("MODEL_INPUT_MODALITIES", &raw, problems)
            .is_some_and(|words| words.iter().any(|w| w == "image")),
    };
    let limits = [
        "MODEL_IMAGE_MAX_BYTES",
        "MODEL_IMAGE_MAX_COUNT",
        "MODEL_IMAGE_MAX_SIDE",
        "MODEL_IMAGE_SOURCES",
    ];
    if !sees {
        for name in limits {
            if get(name).is_some() {
                problems.push(format!(
                    "{name} is set but MODEL_INPUT_MODALITIES does not include `image`: set it to `text,image` or remove {name}"
                ));
            }
        }
        return None;
    }
    let number = |name: &str,
                  default: u64,
                  range: std::ops::RangeInclusive<u64>,
                  problems: &mut Vec<String>| {
        match get(name) {
            None => default,
            Some(raw) => match raw.trim().parse::<u64>() {
                Ok(n) if range.contains(&n) => n,
                _ => {
                    problems.push(format!(
                        "{name} must be a whole number from {} to {}",
                        range.start(),
                        range.end()
                    ));
                    default
                }
            },
        }
    };
    let max_bytes = number(
        "MODEL_IMAGE_MAX_BYTES",
        IMAGE_MAX_BYTES_DEFAULT,
        1..=IMAGE_MAX_BYTES_LIMIT,
        problems,
    );
    let max_count = number(
        "MODEL_IMAGE_MAX_COUNT",
        IMAGE_MAX_COUNT_DEFAULT as u64,
        1..=IMAGE_MAX_COUNT_LIMIT as u64,
        problems,
    );
    let max_side = number(
        "MODEL_IMAGE_MAX_SIDE",
        u64::from(IMAGE_MAX_SIDE_DEFAULT),
        u64::from(*IMAGE_MAX_SIDE_RANGE.start())..=u64::from(*IMAGE_MAX_SIDE_RANGE.end()),
        problems,
    );
    if max_bytes.saturating_mul(max_count) > IMAGE_REQUEST_MAX_BYTES {
        problems.push(format!(
            "MODEL_IMAGE_MAX_BYTES ({max_bytes}) times MODEL_IMAGE_MAX_COUNT ({max_count}) is over {} MiB, the most a request may carry: lower one of them",
            IMAGE_REQUEST_MAX_BYTES / (1024 * 1024)
        ));
    }
    let sources = match get("MODEL_IMAGE_SOURCES") {
        None => BTreeSet::from([ImageOrigin::Person, ImageOrigin::Workspace]),
        Some(raw) => {
            let mut set = BTreeSet::new();
            for word in raw.split(',').map(str::trim) {
                match word {
                    "person" => set.insert(ImageOrigin::Person),
                    "workspace" => set.insert(ImageOrigin::Workspace),
                    "mcp" => set.insert(ImageOrigin::Mcp),
                    _ => {
                        problems.push(
                            "MODEL_IMAGE_SOURCES must be a comma-separated subset of `person`, `workspace`, `mcp`"
                                .into(),
                        );
                        return None;
                    }
                };
            }
            set
        }
    };
    Some(ImageLimits {
        max_bytes,
        max_count: usize::try_from(max_count).unwrap_or(IMAGE_MAX_COUNT_DEFAULT),
        max_side: u32::try_from(max_side).unwrap_or(IMAGE_MAX_SIDE_DEFAULT),
        sources,
    })
}

/// `MODEL_ALIASES_FILE`: the per-model profiles (ADR 0063, ADR 0064), JSON only for now. Each
/// problem names the file and the profile or preset and key it is about; an unreadable file is one
/// problem, and an empty set is returned either way, so the rest of the configuration is still
/// reported.
/// The aliases among `aliases` that cannot be an OpenTelemetry label ([ANR-1512]), sorted and
/// without duplicates.
///
/// A metric labelled by an alias outside [`adam_otel::labels::Name`]'s alphabet is **not emitted
/// at all** — no substitute label, no counter of refusals — so a deployment using one loses every
/// model metric and nothing else says so.
pub(super) fn aliases_outside_labels<'a>(
    aliases: impl IntoIterator<Item = &'a str>,
) -> Vec<&'a str> {
    let mut out: Vec<&str> = aliases.into_iter().collect();
    out.sort_unstable();
    out.dedup();
    out.retain(|alias| adam_otel::labels::Name::new(*alias).is_err());
    out
}

/// Warn, once per alias, when an alias cannot be an OTel label ([ANR-1512]): the deployment keeps
/// booting (refusing would stop a deployment that boots today, which is the owner's to ask for) and
/// nothing is normalised (a lower-cased alias is a different model to the gateway).
pub(super) fn warn_about_aliases(
    file: Option<&std::path::Path>,
    profiles: &ModelProfiles,
    model: &str,
) {
    let source = if file.is_some() {
        "MODEL_ALIASES_FILE"
    } else {
        "MODEL"
    };
    let aliases = profiles
        .profiles
        .keys()
        .map(String::as_str)
        .chain((!model.is_empty()).then_some(model));
    for alias in aliases_outside_labels(aliases) {
        tracing::warn!(
            alias = %alias,
            source,
            "this alias cannot be an OpenTelemetry label, so every model metric for it is \
             dropped: labels accept [a-z0-9._-] and at most 64 bytes (ANR-1512)"
        );
    }
}

pub(super) fn parse_profiles(
    path: Option<&std::path::Path>,
    problems: &mut Vec<String>,
) -> ModelProfiles {
    const NAME: &str = "MODEL_ALIASES_FILE";
    let Some(path) = path else {
        return ModelProfiles::default();
    };
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            problems.push(format!("{NAME} {shown:?} cannot be read: {}", e.kind()));
            return ModelProfiles::default();
        }
    };
    match ModelProfiles::parse_json(&text) {
        Ok(profiles) => profiles,
        Err(errors) => {
            for error in errors {
                problems.push(format!("{NAME} {shown:?}: {error}"));
            }
            ModelProfiles::default()
        }
    }
}

/// Whether the startup log warns that the alias has no `maxOutputTokensLimit` (ADR 0064): a
/// profiles file is set and the profile gives none (or does not exist). With no file the 128,000
/// fallback is logged at `info`, not as a warning.
pub(super) fn warns_no_output_limit(
    model_aliases_file: Option<&std::path::Path>,
    profiles: &ModelProfiles,
    alias: &str,
) -> bool {
    model_aliases_file.is_some()
        && !alias.is_empty()
        && profiles
            .profile(alias)
            .and_then(|p| p.max_output_tokens_limit)
            .is_none()
}

/// `MODEL_EXTRA_BODY`: a JSON object, or a problem. The message names what is wrong and never
/// repeats the value (a parse error of `serde_json` says where, not what).
pub(super) fn parse_extra_body(
    raw: &Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let raw = raw.as_deref()?;
    let value: serde_json::Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(e) => {
            problems.push(format!(
                "MODEL_EXTRA_BODY is not valid JSON ({}, line {} column {})",
                match e.classify() {
                    serde_json::error::Category::Eof => "it ends too soon",
                    _ => "it does not parse",
                },
                e.line(),
                e.column()
            ));
            return None;
        }
    };
    let serde_json::Value::Object(map) = value else {
        problems.push(
            "MODEL_EXTRA_BODY must be a JSON object, like {\"reasoning_effort\":\"medium\"}".into(),
        );
        return None;
    };
    // The members the runtime owns on each wire (the clients refuse the same lists).
    let owned: &[&str] = match wire {
        Wire::Chat => &["model", "messages", "tools", "tool_choice", "stream"],
        Wire::Anthropic => &[
            "model",
            "max_tokens",
            "system",
            "messages",
            "tools",
            "tool_choice",
            "stream",
        ],
        Wire::Responses => &[
            "model",
            "input",
            "instructions",
            "tools",
            "tool_choice",
            "stream",
            "store",
            "include",
            "previous_response_id",
        ],
    };
    for key in owned {
        if map.contains_key(*key) {
            problems.push(format!(
                "MODEL_EXTRA_BODY may not set `{key}`: the runtime owns it"
            ));
            return None;
        }
    }
    // A member of the chat shape on another wire is a request the provider answers with a 400
    // (or ignores): refused at startup, never dropped.
    if wire != Wire::Chat {
        let chat_shaped: &[&str] = if wire == Wire::Anthropic {
            // `thinking` and `max_tokens` are Messages members (the first is welcome, the second
            // is the runtime's, refused above).
            &[
                "reasoning_effort",
                "max_completion_tokens",
                "stream_options",
            ]
        } else {
            &[
                "messages",
                "reasoning_effort",
                "max_tokens",
                "max_completion_tokens",
                "stream_options",
                "thinking",
            ]
        };
        for key in chat_shaped.iter().copied() {
            if map.contains_key(key) {
                problems.push(format!(
                    "MODEL_EXTRA_BODY sets `{key}`, which only fits MODEL_WIRE=chat: on `{wire}` use the wire's own member (for the level, a profile's reasoning effort) or set MODEL_WIRE=chat"
                ));
                return None;
            }
        }
    }
    Some(map).filter(|map| !map.is_empty())
}

/// The largest `DEFAULT_MODEL_CONTEXT_WINDOW`: the largest count a `usage/v1` report may carry
/// (2^53 - 1, the largest integer a JSON number keeps exactly), the same bound as a profile's
/// `contextWindow`.
pub use adam_model::MAX_CONTEXT_WINDOW;

/// The variable of the window of the model `MODEL` names when its profile names none (ADR 0088).
pub(super) const DEFAULT_CONTEXT_WINDOW_VAR: &str = "DEFAULT_MODEL_CONTEXT_WINDOW";

/// The deprecated alias of [`DEFAULT_CONTEXT_WINDOW_VAR`], kept for one minor release (ADR 0088
/// decision 2).
pub(super) const DEPRECATED_CONTEXT_WINDOW_VAR: &str = "MODEL_CONTEXT_WINDOW";

/// `DEFAULT_MODEL_CONTEXT_WINDOW`, else its deprecated alias `MODEL_CONTEXT_WINDOW` (ADR 0088
/// decision 2). The alias is read only when the new variable is unset, and warns once (this runs
/// once, at startup). Both set to different values is a problem naming both: two answers to one
/// question fail closed. Both set to the same value is that value, with the warning.
pub(super) fn parse_default_context_window(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<u64> {
    let current = get(DEFAULT_CONTEXT_WINDOW_VAR);
    let Some(deprecated) = get(DEPRECATED_CONTEXT_WINDOW_VAR) else {
        return current
            .and_then(|raw| parse_context_window(DEFAULT_CONTEXT_WINDOW_VAR, &raw, problems));
    };
    tracing::warn!(
        variable = DEPRECATED_CONTEXT_WINDOW_VAR,
        rename_to = DEFAULT_CONTEXT_WINDOW_VAR,
        "a deprecated context window variable is set: rename it (ADR 0088)"
    );
    let alias = parse_context_window(DEPRECATED_CONTEXT_WINDOW_VAR, &deprecated, problems);
    let Some(current) = current else {
        return alias;
    };
    let window = parse_context_window(DEFAULT_CONTEXT_WINDOW_VAR, &current, problems);
    if let (Some(window), Some(alias)) = (window, alias)
        && window != alias
    {
        problems.push(format!(
            "{DEFAULT_CONTEXT_WINDOW_VAR} and {DEPRECATED_CONTEXT_WINDOW_VAR} (its deprecated \
             alias) give different windows: set {DEFAULT_CONTEXT_WINDOW_VAR} alone"
        ));
        return None;
    }
    window
}

/// The variable `name` (`DEFAULT_MODEL_CONTEXT_WINDOW` or its alias): a whole number of tokens
/// from 1 to [`MAX_CONTEXT_WINDOW`], or a problem.
pub(super) fn parse_context_window(
    name: &str,
    raw: &str,
    problems: &mut Vec<String>,
) -> Option<u64> {
    match raw.trim().parse::<u64>() {
        Ok(window) if (1..=MAX_CONTEXT_WINDOW).contains(&window) => Some(window),
        _ => {
            problems.push(format!(
                "{name} must be a whole number of tokens from 1 to {MAX_CONTEXT_WINDOW}, like 131072"
            ));
            None
        }
    }
}

/// The default of `MODEL_PARK_LIMIT`: 24 hours.
pub(super) const MODEL_PARK_LIMIT_DEFAULT: Duration = Duration::from_secs(24 * 60 * 60);

/// The range of `MODEL_PARK_LIMIT`: a minute to thirty days.
pub(super) const MODEL_PARK_LIMIT_RANGE: std::ops::RangeInclusive<Duration> =
    Duration::from_secs(60)..=Duration::from_secs(30 * 24 * 60 * 60);

/// `MODEL_SWITCH_CONFIRM` (ADR 0097): `on` (also unset) or `off`; any other word is a startup
/// problem, never a silent fallback to a run that does not ask.
pub(super) fn parse_switch_confirm(
    raw: &Option<String>,
    problems: &mut Vec<String>,
) -> adam_model::SwitchConfirm {
    let Some(raw) = raw.as_deref() else {
        return adam_model::SwitchConfirm::default();
    };
    adam_model::SwitchConfirm::parse(raw).unwrap_or_else(|| {
        problems.push("MODEL_SWITCH_CONFIRM must be `on` or `off`".into());
        adam_model::SwitchConfirm::default()
    })
}

/// `MODEL_URGENCY_CEILING`, `MODEL_URGENCY_FALLBACK` and `MODEL_URGENCY_RETENTION` (ADR 0098):
/// each a word, unset meaning the default of [`adam_model::UrgencyPolicy`]; any other word is a
/// startup problem, never a silent fallback to a call that waits (or does not).
pub(super) fn parse_urgency_policy(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> adam_model::UrgencyPolicy {
    use adam_model::{DeferredOrder, Fallback, RetentionPolicy, Urgency};
    let mut policy = adam_model::UrgencyPolicy::default();
    if let Some(raw) = get("MODEL_URGENCY_CEILING") {
        match Urgency::parse(&raw) {
            Some(level) => policy.ceiling = level,
            None => problems
                .push("MODEL_URGENCY_CEILING must be `interactive`, `deferred` or `bulk`".into()),
        }
    }
    if let Some(raw) = get("MODEL_URGENCY_FALLBACK") {
        match Fallback::parse(&raw) {
            Some(fallback) => policy.fallback = fallback,
            None => problems.push("MODEL_URGENCY_FALLBACK must be `nearest` or `fail`".into()),
        }
    }
    if let Some(raw) = get("MODEL_URGENCY_DEFERRED_ORDER") {
        match DeferredOrder::parse(&raw) {
            Some(order) => policy.deferred_order = order,
            None => problems.push(
                "MODEL_URGENCY_DEFERRED_ORDER must be `tier-first` or `off-peak-first`".into(),
            ),
        }
    }
    if let Some(raw) = get("MODEL_URGENCY_RETENTION") {
        match RetentionPolicy::parse(&raw) {
            Some(retention) => policy.retention = retention,
            None => problems.push("MODEL_URGENCY_RETENTION must be `allow` or `forbid`".into()),
        }
    }
    policy
}

/// `MODEL_PEAK_HOURS` (ADR 0098, slice D8): unset or empty is no hours; anything the grammar of
/// [`adam_model::PeakHours`] refuses is a startup problem.
pub(super) fn parse_peak_hours(
    raw: &Option<String>,
    problems: &mut Vec<String>,
) -> Option<adam_model::PeakHours> {
    let raw = raw.as_deref().filter(|r| !r.trim().is_empty())?;
    match adam_model::PeakHours::parse(raw) {
        Ok(hours) => Some(hours),
        Err(error) => {
            problems.push(format!(
                "MODEL_PEAK_HOURS must be like `Mon-Fri 01:00-04:00,06:00-10:00 UTC`: {error}"
            ));
            None
        }
    }
}

/// `MODEL_BACKGROUND_WINDOW` (ADR 0098, slice D2): `off` (also unset), `soonest`, `2h` or `8h`; any
/// other word is a startup problem, and so is a window on a wire that has no background mode.
pub(super) fn parse_background_window(
    raw: &Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> Option<adam_model_responses::BackgroundWindow> {
    use adam_model_responses::BackgroundWindow;
    let raw = raw.as_deref()?;
    let window = match raw.trim().to_ascii_lowercase().as_str() {
        "off" => return None,
        "soonest" => BackgroundWindow::Soonest,
        "2h" => BackgroundWindow::TwoHours,
        "8h" => BackgroundWindow::EightHours,
        _ => {
            problems.push("MODEL_BACKGROUND_WINDOW must be `off`, `soonest`, `2h` or `8h`".into());
            return None;
        }
    };
    if wire != Wire::Responses {
        problems.push(
            "MODEL_BACKGROUND_WINDOW only fits MODEL_WIRE=responses (background mode is a feature of OpenAI's Responses API)"
                .into(),
        );
        return None;
    }
    Some(window)
}

/// `MODEL_BATCH` (ADR 0098, slices D4, D5 and D12): a boolean, off when unset. Every wire has a batch
/// now; a provider that does not offer it in this shape is refused by `MODEL_PROVIDER`.
pub(super) fn parse_batch(
    get: &impl Fn(&str) -> Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> bool {
    // The chat wire speaks OpenAI Batch too (ADR 0098, slice D12): `/v1/chat/completions` lines.
    let _ = wire;
    parse_flag(get, "MODEL_BATCH", problems)
}

/// `MODEL_PROVIDER` (ADR 0098, slice D6): `deepinfra`, `openrouter` or `together`, unset for none.
/// Any other word, a wire the provider does not speak, and a setting that turns on a mechanism the
/// provider does not offer in a shape the client sends (`wanted`: batch, background, the tier) are
/// startup problems, so the refusal is here and not a 404 at the provider.
pub(super) fn parse_provider(
    raw: &Option<String>,
    wire: Wire,
    wanted: (bool, bool, Option<adam_model_openai::ServiceTier>),
    problems: &mut Vec<String>,
) -> Option<adam_model::Provider> {
    use adam_model::{Mechanism, Provider};
    let raw = raw.as_deref()?;
    let Some(provider) = Provider::parse(raw) else {
        problems.push("MODEL_PROVIDER must be `deepinfra`, `openrouter` or `together`".into());
        return None;
    };
    let offers = provider.offers();
    let speaks = offers.wires();
    if !speaks.contains(&wire) {
        let list = speaks
            .iter()
            .map(|w| format!("`{w}`"))
            .collect::<Vec<_>>()
            .join(" or ");
        problems.push(format!(
            "MODEL_PROVIDER={provider} is declared to speak the {list} wire, not `{wire}` (its endpoints, as its documentation lists them): set MODEL_WIRE accordingly or unset MODEL_PROVIDER"
        ));
        return Some(provider);
    }
    let (batch, background, tier) = wanted;
    for (on, setting, mechanism) in [
        (batch, "MODEL_BATCH", Mechanism::Batch),
        (background, "MODEL_BACKGROUND_WINDOW", Mechanism::Background),
        (tier.is_some(), "MODEL_SERVICE_TIER", Mechanism::Tier),
    ] {
        if !on {
            continue;
        }
        if let Some(why) = offers.refusal(mechanism, wire) {
            problems.push(format!("MODEL_PROVIDER with {setting}: {why}"));
        }
    }
    if let Some(tier) = tier
        && offers.refusal(Mechanism::Tier, wire).is_none()
        && !offers.accepts_tier(wire, tier.word())
    {
        problems.push(format!(
            "MODEL_PROVIDER={provider} does not accept the service tier `{}`",
            tier.word()
        ));
    }
    Some(provider)
}

/// `MODEL_SERVICE_TIER` (ADR 0098, slice D7): `flex` or `spot`, unset for none; the tier is a
/// parameter of the chat wire only.
pub(super) fn parse_service_tier(
    get: &impl Fn(&str) -> Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> Option<adam_model_openai::ServiceTier> {
    let raw = get("MODEL_SERVICE_TIER")?;
    let Some(tier) = adam_model_openai::ServiceTier::parse(&raw) else {
        problems.push("MODEL_SERVICE_TIER must be `flex` or `spot`".into());
        return None;
    };
    if wire != Wire::Chat {
        problems.push(
            "MODEL_SERVICE_TIER only fits MODEL_WIRE=chat (a service tier is a parameter of the chat completions API)"
                .into(),
        );
        return None;
    }
    Some(tier)
}

/// `MODEL_TIER_BUDGET_RETRIES`, `_BACKOFF` and `_MAX_WAIT`: how hard a tier call tries, over
/// [`adam_model_openai::TierBudget::default`]. `fall_back` is what `MODEL_URGENCY_FALLBACK` says.
/// `None` without a tier; a budget set without one is a startup problem.
pub(super) fn parse_tier_budget(
    get: &impl Fn(&str) -> Option<String>,
    tier: Option<adam_model_openai::ServiceTier>,
    fallback: adam_model::Fallback,
    problems: &mut Vec<String>,
) -> Option<adam_model_openai::TierBudget> {
    const NAMES: [&str; 3] = [
        "MODEL_TIER_BUDGET_RETRIES",
        "MODEL_TIER_BUDGET_BACKOFF",
        "MODEL_TIER_BUDGET_MAX_WAIT",
    ];
    if tier.is_none() {
        for name in NAMES {
            if get(name).is_some() {
                problems.push(format!(
                    "{name} is for MODEL_SERVICE_TIER: set a tier (on MODEL_WIRE=chat) or unset it"
                ));
            }
        }
        return None;
    }
    let mut budget = adam_model_openai::TierBudget {
        fall_back: fallback == adam_model::Fallback::Nearest,
        ..adam_model_openai::TierBudget::default()
    };
    if let Some(raw) = get(NAMES[0]) {
        match raw.trim().parse::<u32>() {
            Ok(n) if n <= 10 => budget.retries = n,
            _ => problems.push(format!("{} must be a whole number from 0 to 10", NAMES[0])),
        }
    }
    let span = |name: &str, max: Duration, problems: &mut Vec<String>| {
        let raw = get(name)?;
        let found = parse_span(&raw).filter(|d| (Duration::from_millis(1)..=max).contains(d));
        if found.is_none() {
            problems.push(format!(
                "{name} must be a time such as `500ms`, `2s` or `1m` (whole seconds without a unit), from 1ms to {}s",
                max.as_secs()
            ));
        }
        found
    };
    if let Some(d) = span(NAMES[1], Duration::from_secs(300), problems) {
        budget.backoff = d;
    }
    if let Some(d) = span(NAMES[2], Duration::from_secs(600), problems) {
        budget.max_wait = d;
    }
    Some(budget)
}

/// `MODEL_JOB_MAX_WAIT` (ADR 0098, slice D4): the most a run waits on one provider job, within
/// [`MODEL_PARK_LIMIT_RANGE`]; unset is the mechanism's own window. It means nothing without a
/// mechanism that makes jobs (`MODEL_BATCH`, `MODEL_BACKGROUND_WINDOW`), so there it is a problem.
pub(super) fn parse_job_max_wait(
    raw: &Option<String>,
    has_jobs: bool,
    problems: &mut Vec<String>,
) -> Option<Duration> {
    let raw = raw.as_deref()?;
    let Some(cap) = parse_span(raw).filter(|d| MODEL_PARK_LIMIT_RANGE.contains(d)) else {
        problems.push(
            "MODEL_JOB_MAX_WAIT must be whole seconds or a whole number with `s`, `m`, `h` or `d`, from 60s to 30d, like 24h".into(),
        );
        return None;
    };
    if !has_jobs {
        problems.push(
            "MODEL_JOB_MAX_WAIT is for provider jobs: set MODEL_BATCH=true or MODEL_BACKGROUND_WINDOW (on MODEL_WIRE=responses), or unset it"
                .into(),
        );
        return None;
    }
    Some(cap)
}

/// A time: whole seconds, or a whole number with `ms`, `s`, `m`, `h` or `d`.
pub(super) fn parse_span(raw: &str) -> Option<Duration> {
    let raw = raw.trim();
    let (digits, unit) = match raw.find(|c: char| !c.is_ascii_digit()) {
        Some(at) => raw.split_at(at),
        None => (raw, "s"),
    };
    let millis = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(millis))
        .map(Duration::from_millis)
}

/// `MODEL_PARK_LIMIT`: whole seconds, or a whole number with `s`, `m`, `h` or `d`, within
/// [`MODEL_PARK_LIMIT_RANGE`].
pub(super) fn parse_park_limit(raw: &Option<String>, problems: &mut Vec<String>) -> Duration {
    let Some(raw) = raw.as_deref().map(str::trim) else {
        return MODEL_PARK_LIMIT_DEFAULT;
    };
    let (digits, unit) = match raw.find(|c: char| !c.is_ascii_digit()) {
        Some(at) => raw.split_at(at),
        None => (raw, "s"),
    };
    let scale = match unit {
        "s" => Some(1),
        "m" => Some(60),
        "h" => Some(3600),
        "d" => Some(86_400),
        _ => None,
    };
    let limit = scale
        .zip(digits.parse::<u64>().ok())
        .and_then(|(scale, n)| n.checked_mul(scale))
        .map(Duration::from_secs)
        .filter(|limit| MODEL_PARK_LIMIT_RANGE.contains(limit));
    limit.unwrap_or_else(|| {
        problems.push(
            "MODEL_PARK_LIMIT must be whole seconds or a whole number with `s`, `m`, `h` or `d`, from 60s to 30d, like 24h".into(),
        );
        MODEL_PARK_LIMIT_DEFAULT
    })
}

/// `MODEL_ECHO_REASONING`: `reasoning_content`, `reasoning`, or off (`false`, `off`, `no`, `0`).
pub(super) fn parse_echo_reasoning(
    raw: &Option<String>,
    problems: &mut Vec<String>,
) -> Option<ReasoningField> {
    match raw.as_deref().map(str::trim) {
        None | Some("false" | "off" | "no" | "0") => None,
        Some("reasoning_content") => Some(ReasoningField::ReasoningContent),
        Some("reasoning") => Some(ReasoningField::Reasoning),
        Some(_) => {
            problems.push(
                "MODEL_ECHO_REASONING must be `reasoning_content`, `reasoning` or `false`".into(),
            );
            None
        }
    }
}

/// `MODEL_PROMPT_CACHE_KEY`: `off` (also unset) or `conversation`, or a problem.
pub(super) fn parse_prompt_cache_key(
    raw: &Option<String>,
    problems: &mut Vec<String>,
) -> PromptCacheKey {
    match raw.as_deref().map(str::trim) {
        None | Some("off") => PromptCacheKey::Off,
        Some("conversation") => PromptCacheKey::Conversation,
        Some(_) => {
            problems.push("MODEL_PROMPT_CACHE_KEY must be `off` or `conversation`".into());
            PromptCacheKey::Off
        }
    }
}
