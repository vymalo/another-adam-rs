//! The optional features of the A2A server: push, card signing, schedules, resources, the catalogue.

use super::*;
use secrecy::ExposeSecret as _;

/// The optional features of the A2A server: **nothing is on by default**.
#[derive(Clone, Debug, Default)]
pub struct A2aSettings {
    /// `A2A_PUSH_*`: push notifications. `None`: off.
    pub push: Option<PushSettings>,
    /// `A2A_CARD_SIGNING_*`: the signature of the agent card. `None`: unsigned.
    pub card_signing: Option<CardSigning>,
    /// `A2A_DOCS`: Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, public. **Off** unless the variable says
    /// `true`, and then only with [`standard`](Self::standard).
    pub docs: bool,
    /// `standard` in `A2A_BINDINGS` (`a2a.bindings`, ADR 0108): the standard A2A bindings (JSON-RPC and HTTP+JSON, behind the
    /// bearer token). **Off** unless `A2A_BINDINGS` names it.
    pub standard: bool,
    /// `signed` in `A2A_BINDINGS`: the agent's own API on `/rpc`, on the compact signed wire. **Off** unless `A2A_BINDINGS` names
    /// it; it needs the `VERIFY_*` settings ([`crate::RpcConfig`]).
    pub signed: bool,
    /// `A2A_SCHEDULES` (`a2a.schedules`): `schedules/v1`. `None` (the default): the card lists nothing and the calls are
    /// refused.
    pub schedules: Option<SchedulesSettings>,
    /// `A2A_MEMORY` (`a2a.memory`): `memory/v1`. `false` (the default): the card lists nothing and the calls are refused.
    /// It needs `PERSON_MODE`, because every call is a verified person's.
    pub memory: bool,
    /// `A2A_RESOURCES` (`a2a.resources`): `resources/v1` (ADR 0117). **On by default**, and then it reports only to the
    /// callers of `A2A_RESOURCES_BEARER_TOKENS`: with none, nobody receives anything. `None`: off, the card lists nothing.
    pub resources: Option<ResourcesSettings>,
    /// `A2A_CATALOG` (`a2a.catalog`): the public API catalogue's section, as JSON. `None`: the catalogue lists the A2A endpoint
    /// at the origin of `PUBLIC_URL` (ADR 0103).
    pub catalog: Option<adam_a2a::CatalogSection>,
}

/// `schedules/v1` as the deployment turned it on (`A2A_SCHEDULES*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchedulesSettings {
    /// What a caller may do.
    pub limits: adam_schedule::OwnedLimits,
}

impl SchedulesSettings {
    /// `None` unless `A2A_SCHEDULES` is true; a bound out of range is a problem and the default.
    fn parse(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Option<Self> {
        let on = parse_flag(get, "A2A_SCHEDULES", problems);
        let mut bounded = |name: &str, default: u64, max: u64| {
            let n = parse_or(get, name, default, problems);
            if on && (n == 0 || n > max) {
                problems.push(format!("{name} must be between 1 and {max}, got {n}"));
                return default;
            }
            n
        };
        let per_caller = bounded("A2A_SCHEDULES_MAX_PER_CALLER", 20, 1000);
        let interval = bounded("A2A_SCHEDULES_MIN_INTERVAL_SECS", 60, 86_400);
        let prompt = bounded("A2A_SCHEDULES_MAX_PROMPT_BYTES", 16_384, 1_048_576);
        on.then(|| Self {
            limits: adam_schedule::OwnedLimits {
                max_per_caller: usize::try_from(per_caller).unwrap_or(20),
                min_interval: std::time::Duration::from_secs(interval),
                max_prompt_bytes: usize::try_from(prompt).unwrap_or(16_384),
            },
        })
    }
}

/// `resources/v1` as the deployment has it (`A2A_RESOURCES*`, ADR 0117).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResourcesSettings {
    /// The A2A subjects (`token-<index>` of `A2A_BEARER_TOKENS`) of the tokens in `A2A_RESOURCES_BEARER_TOKENS`. Empty: no
    /// recipient, which is not an error.
    pub recipients: Vec<String>,
}

impl ResourcesSettings {
    /// `None` when `A2A_RESOURCES` is `false`; **on** when it is unset. A token of `A2A_RESOURCES_BEARER_TOKENS` that is not in
    /// `a2a_tokens` is a problem (the process exits 78): a recipient must be a caller the server authenticates.
    fn parse(
        get: &impl Fn(&str) -> Option<String>,
        a2a_tokens: &[SecretString],
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let on = match get("A2A_RESOURCES").as_deref() {
            None => true,
            Some(_) => parse_flag(get, "A2A_RESOURCES", problems),
        };
        if !on {
            return None;
        }
        let mut recipients = Vec::new();
        for token in get("A2A_RESOURCES_BEARER_TOKENS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            // The server's subject is the position of the token in the list; the last one wins when a token is listed twice.
            let found = a2a_tokens
                .iter()
                .rposition(|a2a| a2a.expose_secret() == token);
            match found {
                Some(index) => {
                    let subject = format!("token-{index}");
                    if !recipients.contains(&subject) {
                        recipients.push(subject);
                    }
                }
                None => problems.push(
                    "A2A_RESOURCES_BEARER_TOKENS names a token that A2A_BEARER_TOKENS does not hold: a recipient must be a caller of the A2A server"
                        .into(),
                ),
            }
        }
        Some(Self { recipients })
    }
}

/// Push notifications the deployment turned on (`A2A_PUSH_*`): which webhooks they may reach and
/// how delivery behaves. The webhooks' credentials are the clients', in the store, never here.
#[derive(Clone, Debug)]
pub struct PushSettings {
    /// `A2A_PUSH_ALLOWED_URLS`, as written (already checked).
    pub allowed_urls: Vec<String>,
    /// `A2A_PUSH_ALLOW_PRIVATE`.
    pub allow_private_addresses: bool,
    /// `A2A_PUSH_GIVE_UP_AFTER_SECS`.
    pub give_up_after: std::time::Duration,
    /// `A2A_PUSH_REQUEST_TIMEOUT_SECS`.
    pub request_timeout: std::time::Duration,
}

impl PushSettings {
    /// The policy these settings state.
    ///
    /// # Errors
    ///
    /// An allow-list entry that cannot be read ([`PushSettings::parse`] has checked them, so this
    /// does not happen for settings that came from it).
    pub fn policy(&self) -> Result<PushPolicy, adam_a2a::push::PolicyEntryError> {
        Ok(PushPolicy::new(&self.allowed_urls)?
            .allow_private_addresses(self.allow_private_addresses))
    }

    /// Read the `A2A_PUSH_*` variables: `None` when `A2A_PUSH_ALLOWED_URLS` is unset or blank.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let get = |name: &str| not_blank(lookup, name);
        let raw = get("A2A_PUSH_ALLOWED_URLS")?;
        let allowed_urls: Vec<String> = raw
            .split(',')
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
            .collect();
        if let Err(e) = PushPolicy::new(&allowed_urls) {
            problems.push(format!("A2A_PUSH_ALLOWED_URLS: {e}"));
        }
        let allow_private_addresses = parse_flag(&get, "A2A_PUSH_ALLOW_PRIVATE", problems);
        let mut secs = |name: &str, default: u64, max: u64| {
            let n = parse_or(&get, name, default, problems);
            if n == 0 || n > max {
                problems.push(format!("{name} must be between 1 and {max}, got {n}"));
                return std::time::Duration::from_secs(default);
            }
            std::time::Duration::from_secs(n)
        };
        let give_up_after = secs("A2A_PUSH_GIVE_UP_AFTER_SECS", 3600, 604_800);
        let request_timeout = secs("A2A_PUSH_REQUEST_TIMEOUT_SECS", 15, 120);
        Some(Self {
            allowed_urls,
            allow_private_addresses,
            give_up_after,
            request_timeout,
        })
    }
}

/// The key that signs the agent card (`A2A_CARD_SIGNING_*`), read and checked at startup. The
/// key never appears in `Debug` output.
#[derive(Clone, Debug)]
pub struct CardSigning {
    /// The signer: the key, its `kid` and the `jku` if there is one.
    pub signer: CardSigner,
}

impl CardSigning {
    /// Read `A2A_CARD_SIGNING_KEY_FILE` (and `_KEY_ID`, `_JKU`): `None` when the file is not
    /// named. A key id or a `jku` without a key is a problem, and so is a key that cannot be read
    /// or used.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let get = |name: &str| not_blank(lookup, name);
        let kid = get("A2A_CARD_SIGNING_KEY_ID");
        let jku = get("A2A_CARD_SIGNING_JKU");
        if get("A2A_CARD_SIGNING_KEY_FILE").is_none() {
            for (name, set) in [
                ("A2A_CARD_SIGNING_KEY_ID", kid.is_some()),
                ("A2A_CARD_SIGNING_JKU", jku.is_some()),
            ] {
                if set {
                    problems.push(format!("{name} needs A2A_CARD_SIGNING_KEY_FILE"));
                }
            }
            return None;
        }
        let path = parse_file(&get, "A2A_CARD_SIGNING_KEY_FILE", problems)?;
        let pem = match std::fs::read_to_string(&path) {
            Ok(pem) => pem,
            Err(e) => {
                problems.push(format!(
                    "A2A_CARD_SIGNING_KEY_FILE {:?} cannot be read: {}",
                    path.display().to_string(),
                    e.kind()
                ));
                return None;
            }
        };
        // The error names the problem with the key, never its content.
        let signer = match CardSigner::from_pem(&pem, kid.as_deref()) {
            Ok(signer) => signer,
            Err(e) => {
                problems.push(format!("A2A_CARD_SIGNING_KEY_FILE or _KEY_ID: {e}"));
                return None;
            }
        };
        let signer = match jku.as_deref() {
            None => signer,
            Some(jku) => match signer.with_jku(jku) {
                Ok(signer) => signer,
                Err(e) => {
                    problems.push(format!("A2A_CARD_SIGNING_JKU: {e}"));
                    return None;
                }
            },
        };
        Some(Self { signer })
    }
}

impl ServiceConfig {
    /// The public API catalogue (ADR 0103): the `a2a.catalog` section over what the card gives. `name` is the card's.
    ///
    /// The default lists the A2A endpoint (`PUBLIC_URL`) with `service-desc` the agent card, `status` `/healthz` and, while the
    /// docs are on, `service-doc` Swagger UI and `service-meta` the OpenAPI document.
    ///
    /// # Errors
    ///
    /// Every rule the section breaks, each naming its key under `a2a.catalog` and never a value.
    pub fn catalog(&self, name: &str) -> Result<adam_a2a::Catalog, Vec<adam_a2a::CatalogError>> {
        use adam_a2a::{ApiSection, CatalogDefaults, LinkSection};
        let link = |href: &str, media_type: &str| LinkSection {
            href: href.to_owned(),
            media_type: Some(media_type.to_owned()),
            title: None,
        };
        // A process with no A2A front has no `PUBLIC_URL`, and no catalogue is served there.
        let (origin, anchor) = self.public_url.as_ref().map_or_else(
            || ("http://localhost".to_owned(), "http://localhost".to_owned()),
            |url| {
                (
                    url.origin().ascii_serialization(),
                    url.as_str().trim_end_matches('/').to_owned(),
                )
            },
        );
        let mut api = ApiSection {
            anchor,
            title: format!("{name} (A2A)"),
            service_desc: vec![link("/.well-known/agent-card.json", "application/json")],
            service_doc: Vec::new(),
            status: vec![LinkSection {
                href: "/healthz".to_owned(),
                media_type: None,
                title: None,
            }],
            service_meta: Vec::new(),
        };
        if self.a2a.docs {
            api.service_doc = vec![link("/docs", "text/html")];
            api.service_meta = vec![link("/openapi.json", "application/json")];
        }
        let defaults = CatalogDefaults {
            base_url: origin,
            apis: vec![api],
        };
        let section = self
            .a2a
            .catalog
            .clone()
            .unwrap_or(adam_a2a::CatalogSection {
                base_url: None,
                apis: None,
                catalogs: Vec::new(),
                max_age_secs: None,
            });
        adam_a2a::Catalog::from_section(&section, "a2a.catalog", &defaults)
    }
}

impl A2aSettings {
    /// Read the optional A2A variables, adding a problem for each unusable one. `a2a_tokens` is `A2A_BEARER_TOKENS`, which
    /// the tokens of `A2A_RESOURCES_BEARER_TOKENS` must be among.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        a2a_tokens: &[SecretString],
        problems: &mut Vec<String>,
    ) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let docs = parse_flag(&get, "A2A_DOCS", problems);
        if get("A2A_STANDARD").is_some() {
            problems.push(
                "A2A_STANDARD is retired (ADR 0108, amended 2026-12-06): name the bindings in A2A_BINDINGS, `signed`, `standard`, both or none"
                    .into(),
            );
        }
        let (signed, standard) = parse_bindings(&get, problems);
        if docs && !standard {
            problems.push(
                "A2A_DOCS=true needs `standard` in A2A_BINDINGS: the docs describe the standard bindings"
                    .into(),
            );
        }
        let catalog = get("A2A_CATALOG").and_then(|raw| {
            serde_json::from_str::<adam_a2a::CatalogSection>(&raw)
                .map_err(|_| {
                    // The text names the variable and the shape; it never repeats what the file wrote.
                    problems.push(
                        "A2A_CATALOG is not a catalogue section: it holds base_url, apis (anchor, title, service_desc, service_doc, status, service_meta), catalogs and max_age_secs"
                            .into(),
                    );
                })
                .ok()
        });
        Self {
            push: PushSettings::parse(lookup, problems),
            card_signing: CardSigning::parse(lookup, problems),
            docs,
            standard,
            signed,
            schedules: SchedulesSettings::parse(&get, problems),
            memory: parse_flag(&get, "A2A_MEMORY", problems),
            resources: ResourcesSettings::parse(&get, a2a_tokens, problems),
            catalog,
        }
    }
}
