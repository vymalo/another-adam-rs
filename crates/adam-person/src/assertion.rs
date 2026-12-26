//! The assertion: its claims, and every check an agent makes of it.

use std::fmt;

use adam_core::turn::KeySet;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, VerifyingKey};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// The `typ` of the header: it keeps an assertion from being taken for a thread token or an ID token.
pub const TYP: &str = "person+jwt";
/// Seconds either side of the claims' times that are still accepted: an assertion is read from 30
/// seconds before `iat` to 29 after `exp`, as the thread token is.
pub const SKEW_SECS: i64 = 30;
/// The longest assertion read, in bytes.
pub const MAX_ASSERTION_BYTES: usize = 4096;
/// The most bytes of `iss`, `aud` and `jti` each.
pub const MAX_CLAIM_BYTES: usize = 512;

/// What an assertion says about the person's GitHub link: `links.github`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum GithubLink {
    /// Linked: GitHub's id of the account and its login.
    Linked {
        /// GitHub's numeric id.
        id: u64,
        /// The login, for display.
        login: String,
    },
    /// A refresh was refused: the person links again.
    NeedsRelink,
}

impl fmt::Debug for GithubLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GithubLink::Linked { .. } => f.write_str("GithubLink::Linked(..)"),
            GithubLink::NeedsRelink => f.write_str("GithubLink::NeedsRelink"),
        }
    }
}

/// The `links` claim: present only when the person linked an account, the card asks for it and the
/// deployment names the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Links {
    /// The GitHub link.
    pub github: GithubLink,
}

/// What a person is in a project, as the orchestrator says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRole {
    /// Owns the project.
    Owner,
    /// Runs it with the owner.
    Manager,
    /// Works in it.
    Member,
}

/// What the run of a message may do with the project's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectMemory {
    /// It recalls and records: every member may read the chat.
    Write,
    /// It recalls only: the chat is one person's.
    Read,
}

/// The `memory` claim: what the run of a message outside a project may do with what the agent learned with
/// this person. Present only for an agent whose card says it reads it (`params.memory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonMemory {
    /// It recalls and records.
    Write,
    /// It recalls only: the person switched learning off here.
    Read,
    /// It has no memory: the chat keeps nothing, or somebody else wrote in it.
    None,
}

/// The `project` claim: the message belongs to a project the person is in now. Present only for an
/// agent whose card says it reads it (`params.project`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// The project's id.
    pub id: String,
    /// What the person is in it.
    pub role: ProjectRole,
    /// What the run may do with the project's memory. Absent: the run has no memory at all, never
    /// the person's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<ProjectMemory>,
}

/// What an assertion says. The wire names are the field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claims {
    /// The orchestrator's address: the keys are at `{iss}/identity/v1/jwks.json`.
    pub iss: String,
    /// The agent's card URL, as the orchestrator calls it.
    pub aud: String,
    /// The person's pseudonym for this agent, never the e-mail.
    pub sub: String,
    /// The thread.
    pub thr: String,
    /// The job's number, from 1.
    pub job: u32,
    /// `main`, or `ask:<n>`.
    pub caller: String,
    /// 0 for `main`, 1 or more for an ask.
    pub depth: u8,
    /// The A2A message id: one assertion per message.
    pub jti: String,
    /// Issued at, whole seconds.
    pub iat: i64,
    /// Expires at, whole seconds.
    pub exp: i64,
    /// The person's linked accounts, when the agent may be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Links>,
    /// The project the message belongs to, when it belongs to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Project>,
    /// What the run may do with the agent's memory of this person. Absent: the orchestrator does not say,
    /// and the agent's own settings decide. Never beside `project`, which says it for the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<PersonMemory>,
}

impl Claims {
    /// Whether the claims agree with each other and with the contract: a job from 1, `depth` 0
    /// exactly for `main` and 1 or more for `ask:<n>` (n from 1), bounded and non-empty `iss`,
    /// `aud` and `jti`, a `sub` of at most 128 bytes, a `thr` of at most 64, and `exp` not before
    /// `iat`, and a GitHub login of at most 64 bytes (GitHub's own limit is 39) and
    /// a project id of 1 to 64, so that the facts a run keeps stay small, and `memory` only outside a project.
    pub fn is_well_formed(&self) -> bool {
        let bounded = |s: &str| !s.is_empty() && s.len() <= MAX_CLAIM_BYTES;
        let caller_agrees = match self.caller.as_str() {
            "main" => self.depth == 0,
            other => {
                self.depth >= 1
                    && other.strip_prefix("ask:").is_some_and(|n| {
                        !n.is_empty()
                            && n.len() <= 10
                            && !n.starts_with('0')
                            && n.bytes().all(|b| b.is_ascii_digit())
                    })
            }
        };
        let login_fits = match self.links.as_ref().map(|links| &links.github) {
            Some(GithubLink::Linked { login, .. }) => !login.is_empty() && login.len() <= 64,
            _ => true,
        };
        let project_fits = self
            .project
            .as_ref()
            .is_none_or(|project| !project.id.trim().is_empty() && project.id.len() <= 64);
        self.job >= 1
            && login_fits
            && project_fits
            && !(self.project.is_some() && self.memory.is_some())
            && caller_agrees
            && bounded(&self.iss)
            && bounded(&self.aud)
            && bounded(&self.jti)
            && !self.sub.is_empty()
            && self.sub.len() <= 128
            && !self.thr.is_empty()
            && self.thr.len() <= 64
            && self.exp >= self.iat
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    alg: String,
    typ: String,
    kid: String,
}

/// Why an assertion was refused. It names the first check that failed, for a test or an operator;
/// whoever sent the message is told one sentence for all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AssertionError {
    /// Over [`MAX_ASSERTION_BYTES`], not three segments, or a segment that is not strict base64url.
    #[error("the assertion is malformed")]
    Malformed,
    /// The header is not exactly `{alg: EdDSA, typ: person+jwt, kid}`.
    #[error("the assertion's header is not accepted")]
    Header,
    /// The `kid` is not in the published set, or is revoked.
    #[error("the assertion's key is unknown")]
    UnknownKey,
    /// The signature does not verify.
    #[error("the assertion's signature is wrong")]
    Signature,
    /// The claims are not valid JSON of the contract's shape, or disagree.
    #[error("the assertion's claims are not accepted")]
    Claims,
    /// `iss` is not the one the agent is configured with.
    #[error("the assertion's issuer is not accepted")]
    Issuer,
    /// `aud` is not the agent's own card URL.
    #[error("the assertion is for another audience")]
    Audience,
    /// `exp` has passed, beyond the skew.
    #[error("the assertion has expired")]
    Expired,
    /// `iat` is more than the skew in the future.
    #[error("the assertion was issued in the future")]
    NotYetValid,
}

/// What an agent is configured with and trusts: never the message.
#[derive(Debug, Clone, Copy)]
pub struct Expect<'a> {
    /// The issuer, exactly as the orchestrator writes it.
    pub issuer: &'a str,
    /// The agent's own card URL, exactly as the orchestrator spells it.
    pub audience: &'a str,
}

/// Checks an assertion at `now` against `keys`, in the order of the contract, and returns what it
/// says. It does **not** look at `jti` or `thr`: they are the message's and the grant's, and the
/// gate compares them.
///
/// 1. at most [`MAX_ASSERTION_BYTES`], three segments of strict base64url;
/// 2. the header is exactly EdDSA, [`TYP`] and a `kid`: `none`, the HMAC family and every other
///    algorithm are refused whatever key they name;
/// 3. the `kid` is in the set (and not revoked), and the signature verifies;
/// 4. the claims are the contract's, every one present and well formed, no other;
/// 5. `iss` and `aud` are the expected ones, exactly;
/// 6. `exp` is later than now minus [`SKEW_SECS`], and `iat` is not later than now plus the skew.
///
/// # Errors
///
/// [`AssertionError`], naming the first check that fails.
pub fn verify(
    keys: &KeySet,
    token: &str,
    expect: Expect<'_>,
    now: Timestamp,
) -> Result<Claims, AssertionError> {
    if token.len() > MAX_ASSERTION_BYTES {
        return Err(AssertionError::Malformed);
    }
    let mut parts = token.split('.');
    let (Some(h), Some(c), Some(s), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(AssertionError::Malformed);
    };
    let header = decode(h)?;
    let claims = decode(c)?;
    let signature = decode(s)?;
    let header: Header = serde_json::from_slice(&header).map_err(|_| AssertionError::Header)?;
    if header.alg != "EdDSA" || header.typ != TYP {
        return Err(AssertionError::Header);
    }
    let kid =
        adam_core::turn::KeyId::new(header.kid.as_str()).map_err(|_| AssertionError::UnknownKey)?;
    let public = keys.key(&kid).ok_or(AssertionError::UnknownKey)?;
    let signed_len = h.len() + 1 + c.len();
    if !signature_holds(
        public.to_bytes(),
        &token.as_bytes()[..signed_len],
        &signature,
    ) {
        return Err(AssertionError::Signature);
    }
    let claims: Claims = serde_json::from_slice(&claims).map_err(|_| AssertionError::Claims)?;
    if !claims.is_well_formed() {
        return Err(AssertionError::Claims);
    }
    if claims.iss != expect.issuer {
        return Err(AssertionError::Issuer);
    }
    if claims.aud != expect.audience {
        return Err(AssertionError::Audience);
    }
    let now = now.as_second();
    if claims.exp <= now - SKEW_SECS {
        return Err(AssertionError::Expired);
    }
    if claims.iat > now + SKEW_SECS {
        return Err(AssertionError::NotYetValid);
    }
    Ok(claims)
}

fn decode(segment: &str) -> Result<Vec<u8>, AssertionError> {
    URL_SAFE_NO_PAD
        .decode(segment)
        .map_err(|_| AssertionError::Malformed)
}

/// RFC 8032, strict: a non-canonical signature is refused.
fn signature_holds(public: [u8; 32], input: &[u8], signature: &[u8]) -> bool {
    let Ok(signature) = <[u8; 64]>::try_from(signature) else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_bytes(&public) else {
        return false;
    };
    key.verify_strict(input, &Signature::from_bytes(&signature))
        .is_ok()
}
