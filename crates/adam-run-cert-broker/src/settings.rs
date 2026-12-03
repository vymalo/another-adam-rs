//! `RUN_CERT_*`: the settings of the run certificate, read once by every program that issues one
//! (the agents' in-process signer, behind their `signing` feature, and the `run-signer` sidecar), so
//! they can never disagree on a name (ADR 0086).

use adam_core::turn::{DynRunCertIssuer, RenewFraction, RunKeyring, RunSubject};
use url::Url;

use crate::{BrokerError, BrokerIssuer};

/// `lookup(name)` with a blank value counting as unset.
fn not_blank(lookup: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    lookup(name).filter(|value| !value.trim().is_empty())
}

/// Read a variable that names an **existing file**, or report a problem and answer `None`.
fn parse_file(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> Option<std::path::PathBuf> {
    let raw = get(name)?;
    let path = std::path::PathBuf::from(raw.trim());
    if path.is_file() {
        Some(path)
    } else {
        problems.push(format!(
            "{name} {:?} is not a file (name an existing file, or unset it)",
            path.display().to_string()
        ));
        None
    }
}

/// The scheme and host of `url`, never a path, a query or a credential.
fn endpoint_for_logs(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return "<unset>".to_owned();
    }
    match Url::parse(url) {
        Ok(parsed) => match parsed.host_str() {
            Some(host) => match parsed.port() {
                Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
                None => format!("{}://{host}", parsed.scheme()),
            },
            None => "<set>".to_owned(),
        },
        Err(_) => "<set>".to_owned(),
    }
}

/// `RUN_CERT_ISSUER`: which adapter of `RunCertIssuer` a run's certificate comes from. A closed
/// set: `broker` is built; `openbao` is reserved for A6 and refused until then; anything else is a
/// startup problem naming the variable (exit 78).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunCertIssuerKind {
    /// The credential broker's internal route, contract v1 (`adam-run-cert-broker`).
    Broker,
    /// The OpenBao issuer (A6): parsed, not built.
    OpenBao,
}

impl RunCertIssuerKind {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "broker" => Some(Self::Broker),
            "openbao" => Some(Self::OpenBao),
            _ => None,
        }
    }

    /// The value `RUN_CERT_ISSUER` holds.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Broker => "broker",
            Self::OpenBao => "openbao",
        }
    }
}

/// `RUN_CERT_*`: a run's certificate comes from `RUN_CERT_ISSUER_URL`, presenting the projected
/// token in `RUN_CERT_TOKEN_FILE`, trusting the anchors of `RUN_CERT_CA_FILE` beside the system
/// roots, and renewing at `RUN_CERT_RENEW_FRACTION` of the leaf's life (ADR 0086, A3).
///
/// **Nothing is on unless every required variable is set.** All of them unset is off; any of them
/// set without `RUN_CERT_ISSUER`, `RUN_CERT_ISSUER_URL` and `RUN_CERT_TOKEN_FILE` is a startup
/// problem naming the variable (exit 78), because a half-set run certificate would silently sign
/// with the process turn key instead. `RUN_CERT_CA_FILE` and `RUN_CERT_RENEW_FRACTION` are
/// optional, but they too are refused without the three required ones.
///
/// The token itself is never read here: only its file's path. [`issuer`](Self::issuer) builds one
/// issuer per run, and [`keyring`](Self::keyring) the run's keyring over it.
#[derive(Clone)]
pub struct RunCertSettings {
    /// `RUN_CERT_ISSUER`: the adapter.
    pub issuer: RunCertIssuerKind,
    /// `RUN_CERT_ISSUER_URL`: the broker's base URL, without the route.
    pub url: String,
    /// `RUN_CERT_TOKEN_FILE`: the projected token, re-read on every call.
    pub token_file: std::path::PathBuf,
    /// `RUN_CERT_CA_FILE`: PEM anchors trusted beside the system roots, read at startup.
    pub ca_file: Option<std::path::PathBuf>,
    /// `RUN_CERT_RENEW_FRACTION`: when the run key is replaced, two thirds by default.
    pub renew_fraction: RenewFraction,
    /// The OpenBao adapter's own settings, when `RUN_CERT_ISSUER=openbao` (A6).
    pub openbao: Option<OpenBaoSettings>,
    http: crate::HttpClient,
}

/// The `RUN_CERT_OPENBAO_*` variables: what the OpenBao adapter needs beyond the URL and the token
/// file, which every issuer shares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenBaoSettings {
    /// `RUN_CERT_OPENBAO_MOUNT`: the PKI secrets engine's mount, `pki` by default.
    pub mount: String,
    /// `RUN_CERT_OPENBAO_ROLE`: the PKI role that signs a run's request.
    pub role: String,
    /// `RUN_CERT_OPENBAO_AUTH_MOUNT`: the auth method's mount, `kubernetes` by default.
    pub auth_mount: String,
    /// `RUN_CERT_OPENBAO_AUTH_ROLE`: the Kubernetes-auth role the pod logs in as.
    pub auth_role: String,
}

impl RunCertSettings {
    /// Read the `RUN_CERT_*` variables. `None` when none is set (run certificates off); a problem
    /// naming the variable for every missing or malformed one, and `None` too.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let get = |name: &str| not_blank(lookup, name);
        let issuer_raw = get("RUN_CERT_ISSUER");
        let url_raw = get("RUN_CERT_ISSUER_URL");
        let token_raw = get("RUN_CERT_TOKEN_FILE");
        let ca_raw = get("RUN_CERT_CA_FILE");
        let fraction_raw = get("RUN_CERT_RENEW_FRACTION");
        if [&issuer_raw, &url_raw, &token_raw, &ca_raw, &fraction_raw]
            .iter()
            .all(|value| value.is_none())
        {
            return None;
        }
        let off = "unset every RUN_CERT_* variable to turn run certificates off";
        let mut complete = true;
        for (name, value) in [
            ("RUN_CERT_ISSUER", &issuer_raw),
            ("RUN_CERT_ISSUER_URL", &url_raw),
            ("RUN_CERT_TOKEN_FILE", &token_raw),
        ] {
            if value.is_none() {
                problems.push(format!(
                    "{name} is required when any RUN_CERT_* variable is set ({off})"
                ));
                complete = false;
            }
        }

        let issuer = issuer_raw
            .as_deref()
            .and_then(|raw| match RunCertIssuerKind::parse(raw) {
                Some(RunCertIssuerKind::Broker) => Some(RunCertIssuerKind::Broker),
                Some(RunCertIssuerKind::OpenBao) => Some(RunCertIssuerKind::OpenBao),
                None => {
                    problems.push(format!(
                        "RUN_CERT_ISSUER is invalid: {raw:?} (broker, or openbao once built)"
                    ));
                    None
                }
            });
        let url = url_raw.as_deref().and_then(|raw| {
            match Url::parse(raw.trim()) {
                Ok(url)
                    if matches!(url.scheme(), "http" | "https")
                        && url.host_str().is_some()
                        && url.query().is_none()
                        && url.fragment().is_none() =>
                {
                    Some(raw.trim().to_owned())
                }
                _ => {
                    problems.push(
                        "RUN_CERT_ISSUER_URL must be an absolute http(s) URL with a host, no query and no fragment"
                            .into(),
                    );
                    None
                }
            }
        });
        let token_file = parse_file(&get, "RUN_CERT_TOKEN_FILE", problems);
        // The OpenBao adapter's own settings: read only when it is the issuer, so a broker
        // deployment that leaves them out is not asked for them.
        let openbao = if issuer == Some(RunCertIssuerKind::OpenBao) {
            let mount = get("RUN_CERT_OPENBAO_MOUNT").unwrap_or_else(|| "pki".to_owned());
            let auth_mount =
                get("RUN_CERT_OPENBAO_AUTH_MOUNT").unwrap_or_else(|| "kubernetes".to_owned());
            let role = get("RUN_CERT_OPENBAO_ROLE");
            let auth_role = get("RUN_CERT_OPENBAO_AUTH_ROLE");
            for (name, value) in [
                ("RUN_CERT_OPENBAO_ROLE", &role),
                ("RUN_CERT_OPENBAO_AUTH_ROLE", &auth_role),
            ] {
                if value.is_none() {
                    problems.push(format!(
                        "{name} is required when RUN_CERT_ISSUER=openbao (the PKI role that signs \
                         a run's request, and the Kubernetes-auth role the pod logs in as)"
                    ));
                    complete = false;
                }
            }
            role.zip(auth_role)
                .map(|(role, auth_role)| OpenBaoSettings {
                    mount,
                    role,
                    auth_mount,
                    auth_role,
                })
        } else {
            None
        };
        let ca_file = parse_file(&get, "RUN_CERT_CA_FILE", problems);
        let mut fraction_ok = true;
        let renew_fraction = fraction_raw.as_deref().map_or(
            RenewFraction::TWO_THIRDS,
            |raw| match parse_renew_fraction(raw.trim()) {
                Some(fraction) => fraction,
                None => {
                    problems.push(format!(
                        "RUN_CERT_RENEW_FRACTION is invalid: {raw:?} (n/d with 0 < n/d < 1, e.g. 2/3)"
                    ));
                    fraction_ok = false;
                    RenewFraction::TWO_THIRDS
                }
            },
        );

        let (Some(issuer), Some(url), Some(token_file)) = (issuer, url, token_file) else {
            return None;
        };
        if !complete || !fraction_ok || (ca_raw.is_some() && ca_file.is_none()) {
            return None;
        }
        let ca_pem = match ca_file.as_deref() {
            Some(path) => match read_ca_file(path) {
                Ok(pem) => Some(pem),
                Err(why) => {
                    problems.push(format!("RUN_CERT_CA_FILE is unusable: {why}"));
                    return None;
                }
            },
            None => None,
        };
        let http = match crate::http_client(ca_pem.as_deref()) {
            Ok(http) => http,
            Err(why) => {
                problems.push(format!("RUN_CERT_CA_FILE is unusable: {why}"));
                return None;
            }
        };
        Some(Self {
            issuer,
            url,
            token_file,
            ca_file,
            renew_fraction,
            openbao,
            http,
        })
    }

    /// The issuer of `run`: one broker issuer, at the URL and with the token file this
    /// configuration names.
    ///
    /// # Errors
    ///
    /// [`BrokerError`] when the URL the configuration accepted cannot make a route.
    pub fn issuer(&self, run: adam_core::RunId) -> Result<DynRunCertIssuer, BrokerError> {
        if let (RunCertIssuerKind::OpenBao, Some(openbao)) = (self.issuer, &self.openbao) {
            // The run names itself in its request, so one adapter serves every run: nothing here
            // is per run but the key the request carries.
            let url = Url::parse(&self.url).map_err(BrokerError::Url)?;
            let config = crate::OpenBaoConfig {
                url,
                mount: openbao.mount.clone(),
                role: openbao.role.clone(),
                auth_mount: openbao.auth_mount.clone(),
                auth_role: openbao.auth_role.clone(),
                token_file: self.token_file.clone(),
            };
            return Ok(std::sync::Arc::new(crate::OpenBaoIssuer::with_client(
                config,
                self.http.clone(),
            )));
        }
        let issuer =
            BrokerIssuer::with_client(&self.url, &self.token_file, run, self.http.clone())?;
        Ok(std::sync::Arc::new(issuer))
    }

    /// The keyring of `subject`'s run: an issuer per run, and the configured renewal fraction.
    ///
    /// # Errors
    ///
    /// [`BrokerError`] when the URL the configuration accepted cannot make a route.
    pub fn keyring(&self, subject: RunSubject) -> Result<RunKeyring, BrokerError> {
        Ok(RunKeyring::new(self.issuer(subject.run())?, subject)
            .with_renew_fraction(self.renew_fraction))
    }
}

impl std::fmt::Debug for RunCertSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunCertSettings")
            .field("issuer", &self.issuer)
            // The broker's address is a deployment secret: scheme and host only, as the model's.
            .field("url", &endpoint_for_logs(&self.url))
            .field("token_file", &self.token_file)
            .field("ca_file", &self.ca_file)
            .field("renew_fraction", &self.renew_fraction)
            .finish_non_exhaustive()
    }
}

/// `n/d`, both integers, strictly between 0 and 1.
fn parse_renew_fraction(raw: &str) -> Option<RenewFraction> {
    let (numerator, denominator) = raw.split_once('/')?;
    let numerator: u32 = numerator.trim().parse().ok()?;
    let denominator: u32 = denominator.trim().parse().ok()?;
    RenewFraction::new(numerator, denominator).ok()
}

/// The PEM of `path`, capped like the broker's client caps it.
fn read_ca_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("it cannot be read: {e}"))?
        .len();
    if size > crate::MAX_CA_PEM_BYTES as u64 {
        return Err(format!(
            "it is longer than {} bytes",
            crate::MAX_CA_PEM_BYTES
        ));
    }
    std::fs::read(path).map_err(|e| format!("it cannot be read: {e}"))
}
