//! The gate: what an agent does with the assertion a message carries.

use std::fmt;
use std::sync::Arc;

use adam_core::turn::KeyId;
use adam_error::{Classify, ErrorClass};
use serde_json::{Value, json};

use secrecy::SecretString;

use crate::access::Ticket;
use crate::assertion::{AssertionError, Claims, Expect, GithubLink, PersonMemory, Project, verify};
use crate::keys::{Clock, KeyCache, KeySource, KeysUnavailable, SystemClock};

/// What the agent does with `identity/v1` (`PERSON_MODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PersonMode {
    /// The card does not list the extension and nothing is verified: today's behaviour.
    #[default]
    Off,
    /// The card lists the extension. A message with a valid assertion names the person; a message
    /// with none is served as before, but the agent acts as no person. A bad assertion is refused.
    Optional,
    /// A message with no valid assertion is refused.
    Required,
}

impl PersonMode {
    /// The word of the setting.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Optional => "optional",
            Self::Required => "required",
        }
    }
}

impl std::str::FromStr for PersonMode {
    type Err = ();

    fn from_str(word: &str) -> Result<Self, ()> {
        match word {
            "off" => Ok(Self::Off),
            "optional" => Ok(Self::Optional),
            "required" => Ok(Self::Required),
            _ => Err(()),
        }
    }
}

/// The person a message was verified to be sent for: what the assertion said, kept as facts.
/// The assertion itself is not kept.
#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedPerson {
    /// The pseudonym, 43 characters of base64url for the orchestrator's: stable for one person
    /// and this agent, and never the e-mail.
    pub sub: String,
    /// The state of the person's GitHub link, when the assertion says one.
    pub github: Option<GithubLink>,
    /// The project the message belongs to, when the assertion names one.
    pub project: Option<Project>,
    /// What the run may do with the agent's memory of the person, when the assertion says it.
    pub memory: Option<PersonMemory>,
}

impl fmt::Debug for VerifiedPerson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedPerson")
            .field("github", &self.github)
            .field(
                "project",
                &self.project.as_ref().map(|p| (p.role, p.memory)),
            )
            .field("memory", &self.memory)
            .finish_non_exhaustive()
    }
}

impl VerifiedPerson {
    /// The facts as the run's context holds them: `{"sub": "..", "links": {"github": {..}},
    /// "project": {"id": "..", "role": "..", "memory": ".."}, "memory": ".."}`, all but `sub` only when the assertion
    /// carried them.
    pub fn facts(&self) -> Value {
        let mut facts = json!({ "sub": self.sub });
        if let Some(github) = &self.github {
            facts["links"] = json!({ "github": github });
        }
        if let Some(project) = &self.project {
            facts["project"] = json!(project);
        }
        if let Some(memory) = &self.memory {
            facts["memory"] = json!(memory);
        }
        facts
    }

    /// The same facts for work that starts later, with no assertion of its own, such as a schedule's
    /// firing: the project stays, so its work is never taken for the person's own, and its memory
    /// goes, because nobody checks then that the person is still in it. A right to add to the person's own
    /// memory becomes one to read it, because nobody checks then that they still allow it.
    #[must_use]
    pub fn for_later(mut self) -> Self {
        if let Some(project) = &mut self.project {
            project.memory = None;
        }
        if self.memory == Some(PersonMemory::Write) {
            self.memory = Some(PersonMemory::Read);
        }
        self
    }

    /// The facts as [`facts`](Self::facts) writes them, read back. `None` for anything else.
    pub fn from_facts(facts: &Value) -> Option<Self> {
        let sub = facts.get("sub")?.as_str()?.to_owned();
        let github = match facts.pointer("/links/github") {
            Some(link) => Some(serde_json::from_value(link.clone()).ok()?),
            None => None,
        };
        let project = match facts.get("project") {
            Some(project) => Some(serde_json::from_value(project.clone()).ok()?),
            None => None,
        };
        let memory = match facts.get("memory") {
            Some(memory) => Some(serde_json::from_value(memory.clone()).ok()?),
            None => None,
        };
        Some(Self {
            sub,
            github,
            project,
            memory,
        })
    }
}

impl From<Claims> for VerifiedPerson {
    fn from(claims: Claims) -> Self {
        Self {
            sub: claims.sub,
            github: claims.links.map(|links| links.github),
            project: claims.project,
            memory: claims.memory,
        }
    }
}

/// Why a message is refused. The sentence is for the sender: it says that the person is not
/// verified and never which check failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// The mode is `required` and the message carries no assertion.
    #[error(
        "this agent needs to know who you are: the message carries no person assertion (identity/v1)"
    )]
    Missing,
    /// The message carries an assertion this agent does not accept. The check that failed is in
    /// the log, not here.
    #[error("the person assertion of the message is not accepted: you are not verified")]
    Unauthenticated(AssertionError),
    /// The message and the assertion disagree: `jti` is not the message id, or `thr` is not the
    /// thread of the thread-tools grant.
    #[error("the person assertion does not belong to this message: you are not verified")]
    NotThisMessage,
    /// The message follows one of another person: a task's `sub` never changes.
    #[error("this task belongs to another person: you are not verified for it")]
    OtherPerson,
    /// The published keys cannot be had now. Retry later.
    #[error("the person cannot be verified right now: try again shortly")]
    KeysUnavailable,
}

impl Classify for Refusal {
    fn class(&self) -> ErrorClass {
        match self {
            Self::KeysUnavailable => ErrorClass::Transient,
            _ => ErrorClass::Unauthenticated,
        }
    }
}

/// What the gate needs to know about the message, taken from the request by the front.
#[derive(Debug, Clone, Copy)]
pub struct Presented<'a> {
    /// Whether the request activated `identity/v1` (`A2A-Extensions`).
    pub activated: bool,
    /// The `assertion` of the message's metadata entry under the extension's URI, when it is a
    /// string. `None` for a missing entry, or one that holds no such string.
    pub assertion: Option<&'a str>,
    /// The A2A message id.
    pub message_id: &'a str,
    /// The thread the message's thread-tools grant names, when it carries one.
    pub thread: Option<&'a str>,
}

/// The gate of one agent: the mode and what the agent trusts.
pub struct PersonGate {
    mode: PersonMode,
    issuer: String,
    audience: String,
    keys: KeyCache,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for PersonGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersonGate")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl PersonGate {
    /// A gate for `mode` that trusts the assertions `issuer` signs for `audience`, with the keys
    /// `source` publishes, timed by the system clock.
    pub fn new(
        mode: PersonMode,
        issuer: impl Into<String>,
        audience: impl Into<String>,
        source: Arc<dyn KeySource>,
    ) -> Self {
        Self::with_clock(mode, issuer, audience, source, Arc::new(SystemClock))
    }

    /// As [`new`](Self::new), timed by `clock` (a test's).
    pub fn with_clock(
        mode: PersonMode,
        issuer: impl Into<String>,
        audience: impl Into<String>,
        source: Arc<dyn KeySource>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            mode,
            issuer: issuer.into(),
            audience: audience.into(),
            keys: KeyCache::new(source, Arc::clone(&clock)),
            clock,
        }
    }

    /// The mode.
    pub fn mode(&self) -> PersonMode {
        self.mode
    }

    /// Whether the agent reads the extension at all: the mode is not `off`.
    pub fn is_on(&self) -> bool {
        self.mode != PersonMode::Off
    }

    /// Who a message is sent for.
    ///
    /// * `Ok(Some(person))`: the request activated the extension and the assertion passed every
    ///   check (see [`verify`] and the two below).
    /// * `Ok(None)`: no person. Mode `off`; or mode `optional` and the message carries no
    ///   assertion (a request that did not activate the extension counts as carrying none,
    ///   whatever its metadata says).
    /// * `Err`: a message with a bad assertion, whatever the mode; a message with none in mode
    ///   `required`; keys that cannot be had.
    ///
    /// The checks the gate adds to the assertion's own: `jti` is the message id, and `thr` is the
    /// thread of the grant when the message carries one.
    ///
    /// # Errors
    ///
    /// [`Refusal`]. Nothing has been written when it is returned.
    pub async fn read(&self, presented: Presented<'_>) -> Result<Option<VerifiedPerson>, Refusal> {
        Ok(self
            .read_claims(presented)
            .await?
            .map(|(claims, _)| claims.into()))
    }

    /// As [`read`](Self::read), and with the [`Ticket`] the person's token is leased with: the
    /// assertion, the thread and when it ends. The caller hands it to
    /// [`PersonAccess::hold`](crate::PersonAccess::hold) and to nothing else.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read).
    pub async fn read_with_ticket(
        &self,
        presented: Presented<'_>,
    ) -> Result<Option<(VerifiedPerson, Ticket)>, Refusal> {
        Ok(self.read_claims(presented).await?.map(|(claims, token)| {
            let ticket = Ticket {
                sub: claims.sub.clone(),
                thread: claims.thr.clone(),
                expires_at: claims.exp,
                assertion: SecretString::from(token.to_owned()),
            };
            (claims.into(), ticket)
        }))
    }

    async fn read_claims<'t>(
        &self,
        presented: Presented<'t>,
    ) -> Result<Option<(Claims, &'t str)>, Refusal> {
        if self.mode == PersonMode::Off {
            return Ok(None);
        }
        let token = presented
            .assertion
            .filter(|_| presented.activated)
            .filter(|token| !token.is_empty());
        let Some(token) = token else {
            return match self.mode {
                PersonMode::Required => Err(Refusal::Missing),
                _ => Ok(None),
            };
        };
        let kid = kid_of(token);
        let keys = self
            .keys
            .keys_for(kid.as_ref())
            .await
            .map_err(|_: KeysUnavailable| Refusal::KeysUnavailable)?;
        let claims = verify(
            &keys,
            token,
            Expect {
                issuer: &self.issuer,
                audience: &self.audience,
            },
            self.clock.now(),
        )
        .map_err(|error| {
            tracing::warn!(%error, "a person assertion was refused");
            Refusal::Unauthenticated(error)
        })?;
        if claims.jti != presented.message_id
            || presented.thread.is_some_and(|thread| thread != claims.thr)
        {
            tracing::warn!("a person assertion was refused: it is not this message's");
            return Err(Refusal::NotThisMessage);
        }
        Ok(Some((claims, token)))
    }
}

/// The `kid` of the header of `token`, read without trusting it: it only decides which keys to
/// have ready. The verification reads the header again.
fn kid_of(token: &str) -> Option<KeyId> {
    use base64::Engine as _;
    let header = token.split('.').next()?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(header)
        .ok()?;
    let header: Value = serde_json::from_slice(&bytes).ok()?;
    KeyId::new(header.get("kid")?.as_str()?).ok()
}
