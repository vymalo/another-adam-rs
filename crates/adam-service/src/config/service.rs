//! [`ServiceConfig`]: what every process is, whatever agent it serves.

use super::*;

/// What the process is, whatever agent it serves: its role, its database, how it is reached and
/// how many runs it advances at once.
#[derive(Clone)]
pub struct ServiceConfig {
    /// `ROLE`: which halves this process runs.
    pub role: Role,
    /// `DATABASE_URL`.
    pub database_url: SecretString,
    /// `ADAM_DATABASE_*`: the direct URL and the pool (Postgres only; see
    /// [`DatabaseSettings`](crate::database::DatabaseSettings)).
    pub database: crate::database::DatabaseSettings,
    /// `NOTIFY_LOCAL_ONLY`: keep this process's run events local, without
    /// `NOTIFY`. Read by every role: every role runs the `notify` component.
    pub notify_local_only: bool,
    /// `A2A_BEARER_TOKENS`. Empty unless [`Role::runs_control_plane`].
    pub a2a_bearer_tokens: Vec<SecretString>,
    /// `PUBLIC_URL`. `Some` exactly when [`Role::runs_control_plane`].
    pub public_url: Option<Url>,
    /// `LISTEN_ADDR`: the A2A server, or the `/healthz` listener of a worker.
    pub listen_addr: SocketAddr,
    /// `ACTIVITY_LISTEN_ADDR` and `ACTIVITY_BEARER_TOKENS`: the listener of its own that serves
    /// `GET /internal/activity`. `None`: the route is on [`listen_addr`](Self::listen_addr) behind
    /// the A2A tokens, as before (deprecated). Read by every role.
    pub activity: Option<ActivitySettings>,
    /// `WORKERS` and `WORKER_ID`. `Some` exactly when [`Role::runs_workers`].
    pub worker: Option<WorkerSettings>,
    /// The optional A2A features (push notifications, the signature of the card): read only by a
    /// role that serves A2A, and nothing is on unless the environment turns it on.
    pub a2a: A2aSettings,
    /// `SESSION_*`: the limits on the sessions of one conversation and how long an idle one stays
    /// open. Read by every role.
    pub sessions: SessionSettings,
    /// `RUN_RETENTION_DAYS`, `RUN_RETENTION_SWEEP_SECS`: how long finished runs are kept (90 days
    /// by default; `off` keeps all). Read by every role; swept by the roles that run workers.
    pub retention: crate::retention::RetentionSettings,
    /// `DEFAULT_LOCALE`: the agent's default language, a BCP 47 tag; the card lists `locale/v1`
    /// with it when set (ADR 0069). `None`: the card lists nothing.
    pub default_locale: Option<adam_a2a::Locale>,
    /// `UPLOADS_INLINE_MAX_BYTES`: the largest file the agent sends inline, 1 byte to 256 MiB; a larger
    /// one asks for an upload slot (`uploads/v1`; the card carries no params). `None`: the card says
    /// [`DEFAULT_UPLOADS_INLINE_MAX_BYTES`](adam_a2a::DEFAULT_UPLOADS_INLINE_MAX_BYTES). The agent folder's
    /// `limits.max_inline_upload_bytes` wins over it ([`Agents::uploads_inline_max_bytes`](crate::Agents)).
    pub uploads_inline_max_bytes: Option<u64>,
    /// `ADAM_HOOKS_FILE` and `HOOKS_ALLOW_PROGRAMS`: the deployment's hook programs (ADR 0050, slice
    /// P2a). Empty unless the file is named and the switch is on. Read by every role; a program is
    /// started per worker, not here.
    pub hooks: crate::hooks::HooksSettings,
    /// `MODEL_AUTH=injector`, read by every role (the word only): the process's model calls carry a
    /// message's envelope and its binding, so the card lists `prompt-statement/v1` (ADR 0104).
    /// `false` with a key or a device grant: such a card does not list it, and no message is read
    /// for it.
    pub prompt_statement: bool,
    /// `MODEL_WIRE` is `responses` (also unset), read by every role (the word only): the process's
    /// model client names a person's file to the gateway by id, so the card lists `file-refs/v1`
    /// and the file types it takes (`defaultInputModes`). `false` on `chat` or `anthropic`: those
    /// clients refuse a file, so the card promises none.
    pub file_refs: bool,
    /// `LEAF_SOURCE` and its settings, read by every role and every profile (ADR 0109): where the
    /// process gets the leaf it signs with. [`LeafConfig::None`](crate::LeafConfig::None) (the default) holds no leaf.
    pub leaf: crate::leaf::LeafConfig,
    /// `VERIFY_REDIS_URL` and its settings, `IDENTITY_MODE` and `IDENTITY_PROMPT_AUDIENCE`, read by every role and every
    /// profile (ADR 0108 and 0110): the check of a call on `/rpc` and who the user is. Without `VERIFY_REDIS_URL`, no `/rpc`.
    pub rpc: crate::verify::RpcConfig,
    /// `PERSON_*` (ADR 0072): whether the agent reads the person's signed assertion (`identity/v1`),
    /// and what it trusts. Read by every role that serves A2A; mode `off` by default.
    pub person: crate::person::PersonSettings,
}

impl std::fmt::Debug for ServiceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceConfig")
            .field("role", &self.role)
            .field("database_url", &"[REDACTED]")
            .field("notify_local_only", &self.notify_local_only)
            .field("a2a_bearer_tokens", &self.a2a_bearer_tokens.len())
            .field(
                "public_url",
                &self
                    .public_url
                    .as_ref()
                    .map(|u| endpoint_for_logs(u.as_str())),
            )
            .field("listen_addr", &self.listen_addr)
            .field("activity", &self.activity)
            .field("worker", &self.worker)
            .field("a2a", &self.a2a)
            .field("sessions", &self.sessions)
            .field("prompt_statement", &self.prompt_statement)
            .field("file_refs", &self.file_refs)
            .field("leaf", &self.leaf)
            .field("rpc", &self.rpc)
            .field("person", &self.person)
            .field("hooks", &self.hooks.programs().len())
            .finish()
    }
}

impl ServiceConfig {
    /// Read the variables of the table in the [module docs](crate::config) that [`ServiceConfig`] holds
    /// (`ROLE`, `DATABASE_URL`, `NOTIFY_LOCAL_ONLY`, `A2A_BEARER_TOKENS`, `PUBLIC_URL`,
    /// `LISTEN_ADDR` and, for a role that runs workers, `WORKERS` and `WORKER_ID`) through
    /// `lookup` (`None` = unset). A blank value counts as unset.
    ///
    /// Every missing or malformed variable adds a line to `problems`; the returned value then
    /// holds placeholders for it and must not be used. A role does not read the variables of the
    /// halves it does not run.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let role = match Role::from_optional(lookup("ROLE").as_deref()) {
            Ok(role) => role,
            Err(e) => {
                problems.push(format!("ROLE is invalid: {e}"));
                Role::default()
            }
        };

        let mut required = |name: &str| {
            let value = get(name);
            if value.is_none() {
                problems.push(format!("{name} is required"));
            }
            value.unwrap_or_default()
        };
        let database_url = required("DATABASE_URL");
        // The front's variables: only a role that serves A2A needs them.
        let front = role.runs_control_plane();
        let public_url_raw = if front {
            required("PUBLIC_URL")
        } else {
            String::new()
        };
        let tokens_raw = if front {
            required("A2A_BEARER_TOKENS")
        } else {
            String::new()
        };

        let public_url = if front {
            match Url::parse(&public_url_raw) {
                Ok(u) if matches!(u.scheme(), "http" | "https") => Some(u),
                Ok(_) => {
                    problems.push("PUBLIC_URL must be an http(s) URL".into());
                    None
                }
                Err(e) if !public_url_raw.is_empty() => {
                    problems.push(format!("PUBLIC_URL is not a URL: {e}"));
                    None
                }
                Err(_) => None,
            }
        } else {
            None
        };

        let a2a_bearer_tokens: Vec<SecretString> = tokens_raw
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| SecretString::from(t.to_owned()))
            .collect();
        if a2a_bearer_tokens.is_empty() && !tokens_raw.is_empty() {
            problems.push("A2A_BEARER_TOKENS has no usable token".into());
        }

        let listen_addr = parse_or(
            &get,
            "LISTEN_ADDR",
            SocketAddr::from(([0, 0, 0, 0], 8080)),
            problems,
        );

        let activity = ActivitySettings::parse(lookup, listen_addr, &a2a_bearer_tokens, problems);

        let notify_local_only = parse_flag(&get, "NOTIFY_LOCAL_ONLY", problems);

        let worker = role
            .runs_workers()
            .then(|| WorkerSettings::parse(lookup, problems));
        let a2a = if front {
            A2aSettings::parse(lookup, &a2a_bearer_tokens, problems)
        } else {
            A2aSettings::default()
        };

        let default_locale = get("DEFAULT_LOCALE").and_then(|raw| {
            adam_a2a::Locale::parse(raw.trim())
                .map_err(|e| problems.push(format!("DEFAULT_LOCALE is invalid: {e}")))
                .ok()
        });
        let uploads_inline_max_bytes = get("UPLOADS_INLINE_MAX_BYTES").and_then(|raw| {
            match raw.trim().parse::<u64>() {
                Ok(n) if (1..=adam_a2a::UPLOADS_INLINE_MAX_BYTES_CEILING).contains(&n) => Some(n),
                _ => {
                    problems.push(format!(
                        "UPLOADS_INLINE_MAX_BYTES is invalid: a whole number of bytes from 1 to {} (256 MiB), got {raw:?}",
                        adam_a2a::UPLOADS_INLINE_MAX_BYTES_CEILING
                    ));
                    None
                }
            }
        });
        let config = Self {
            role,
            database: crate::database::DatabaseSettings::parse(lookup, &database_url, problems),
            database_url: SecretString::from(database_url),
            notify_local_only,
            a2a_bearer_tokens,
            public_url,
            listen_addr,
            activity,
            worker,
            a2a,
            sessions: SessionSettings::parse(lookup, problems),
            retention: crate::retention::RetentionSettings::parse(lookup, problems),
            default_locale,
            uploads_inline_max_bytes,
            hooks: crate::hooks::HooksSettings::parse(&get, problems),
            // The gateway reads the pair from a call that the injector or the leaf carries (ADR 0104,
            // ADR 0109): the card lists `prompt-statement/v1` for either.
            prompt_statement: is_injector(lookup) || is_leaf(lookup),
            file_refs: not_blank(lookup, "MODEL_WIRE")
                .is_none_or(|wire| wire.trim() == "responses"),
            leaf: crate::leaf::LeafConfig::parse(lookup, problems),
            rpc: crate::verify::RpcConfig::parse(lookup, problems),
            person: crate::person::PersonSettings::parse(lookup, problems),
        };
        // The signed API and the settings it is checked with go together (ADR 0108): naming one without the other is a mistake the
        // start refuses, not a silent absence of `/rpc`.
        if front {
            let verified = config.rpc.verify.is_some();
            if config.a2a.signed && !verified {
                problems.push(
                    "A2A_BINDINGS names `signed`, which needs VERIFY_REDIS_URL and VERIFY_IDP_KEY: the signed API is checked against the identity provider's records"
                        .into(),
                );
            }
            // With nobody verified every call would be refused: a mistake to say, not to serve.
            if config.a2a.memory && !config.person.is_on() {
                problems.push(
                    "A2A_MEMORY needs PERSON_MODE optional or required: a person sees their own memory, and with the mode off nobody is verified"
                        .into(),
                );
            }
            if verified && !config.a2a.signed {
                problems.push(
                    "VERIFY_REDIS_URL is set but A2A_BINDINGS does not name `signed`: add it, or remove the VERIFY_* settings"
                        .into(),
                );
            }
        }
        // Every role reads the names of the retired signing settings and refuses them.
        check_retired_settings(lookup, problems);
        // The catalogue's rules are the configuration's, so a bad `a2a.catalog` stops the start with the others.
        if front && let Err(errors) = config.catalog("adam") {
            problems.extend(errors.iter().map(ToString::to_string));
        }
        config
    }
}
