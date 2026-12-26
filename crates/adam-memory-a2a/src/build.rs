//! [`build_pass`]: the promotion pass a deployment configured (`MEMORY_PROMOTION`, ADR 0096
//! decision 7), built from its settings and the stores its binary holds.
//!
//! Both binaries call it, so they cannot drift: `builtin` is a [`BuiltinPass`] judged by the
//! reviewer the binary gives, `a2a` is an [`A2aPass`] over the delegate the settings name. Either
//! way the L1 half and the pure rule are [`PassLocal`]'s.
//!
//! [`PassOver`] says whose memory the pass works through: the one scope the deployment configured,
//! or every verified holder's, each by itself ([`PerHolder`]). A person's evidence, candidates and
//! lessons then never leave that person's L2 scope.
//!
//! With no [`PassParts::evidence`] the evidence lives as long as the process: a restart forgets it,
//! and the first pass after it resubmits every problem of L1, an upsert.

use std::sync::Arc;

use adam_error::Classify as _;
use adam_memory::{
    Audience, BuiltinPass, DynEvidenceScopes, DynMemoryScopes, DynPromotionPass, DynReviewer,
    DynSiMemory, EvidenceSettings, InProcessEvidence, Kind, LessonSettings, MemoryScope, PassError,
    PassInput, PassLocal, PassReport, PromotionPass, Scope, Sources, l1_label, l1_label_of,
};
use adam_schedule::{PromotionMode, PromotionSettings};
use async_trait::async_trait;
use thiserror::Error;

use crate::{A2aPass, ConfigError, Delegate};

/// Whose memory a pass works through. A closed set (CLAUDE.md rule 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PassOver {
    /// The one L1 scope and L2 scope the deployment configured, for the audience of the input.
    Configured {
        /// The L1 scope the pass reads.
        l1: Scope,
        /// The L2 scope of its evidence and lessons.
        l2: MemoryScope,
    },
    /// Every L1 scope of a verified holder, each with the L2 scope and the audience of its own.
    EachHolder {
        /// The agent whose L1 it is: several agents file evidence into a project's one L2 scope.
        agent: String,
    },
}

impl PassOver {
    /// The pass of `agent`: over each person's memory where the deployment keeps people apart,
    /// else over the scope named after the agent.
    #[must_use]
    pub fn of_agent(agent: &str, per_person: bool) -> Self {
        if per_person {
            Self::EachHolder {
                agent: agent.to_owned(),
            }
        } else {
            Self::Configured {
                l1: Scope::agent(agent, "-", agent),
                l2: MemoryScope::new(agent),
            }
        }
    }
}

/// What a pass is built over: this process's L1 and the L2 lessons.
#[derive(Clone)]
pub struct PassParts {
    /// This process's L1.
    pub l1: DynSiMemory,
    /// Whose memory the pass works through.
    pub over: PassOver,
    /// The L2 lessons: what is read to skip a lesson already served, and where approvals go.
    pub l2: DynMemoryScopes,
    /// What `l2` was built with: its scrubber and bounds also check a delegate's suggested text and
    /// scrub the evidence.
    pub lesson_settings: LessonSettings,
    /// The judge of the `builtin` pass.
    pub reviewer: DynReviewer,
    /// The L2 evidence the pass files its own in and reads every scope's from. `None`: a store of
    /// this process alone (see the module's note); a deployment with a shared evidence store gives
    /// it here.
    pub evidence: Option<DynEvidenceScopes>,
}

/// Why a configured pass cannot be built. The settings were checked at startup, so this is the
/// delegate's own refusal of its URL or token (exit 78).
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum BuildError {
    /// The delegate's URL or token was refused.
    #[error("the promotion delegate is not usable")]
    Delegate(#[from] ConfigError),
    /// The settings name a mode this build does not know (the mode set grew after this crate).
    #[error("this build does not know the configured promotion mode")]
    UnknownMode,
}

/// The pass `settings` asks for, over `parts`.
///
/// # Errors
///
/// [`BuildError::Delegate`] when `a2a` names a URL or token the delegate refuses, and
/// [`BuildError::UnknownMode`] for a mode this build does not know.
pub fn build_pass(
    settings: &PromotionSettings,
    parts: PassParts,
) -> Result<DynPromotionPass, BuildError> {
    let judge = match &settings.mode {
        PromotionMode::Builtin => Judge::Reviewer(parts.reviewer),
        PromotionMode::A2a { url, token } => {
            Judge::Delegate(Delegate::new(url, token.clone())?.timeout(settings.timeout))
        }
        // `PromotionMode` is non-exhaustive: a mode this build does not know is not built.
        _ => return Err(BuildError::UnknownMode),
    };
    let evidence: DynEvidenceScopes = parts.evidence.unwrap_or_else(|| {
        Arc::new(InProcessEvidence::new(
            EvidenceSettings::new(parts.lesson_settings.scrubber.clone()),
            MemoryScope::new("-"),
        ))
    });
    let stores = Stores {
        l1: parts.l1,
        l2: parts.l2,
        evidence,
        lesson_settings: parts.lesson_settings,
        label_key: settings.label_key(),
        judge,
    };
    Ok(match parts.over {
        PassOver::Configured { l1, l2 } => {
            let name = l2.as_str().to_owned();
            let label = l1_label(&stores.label_key, &l1);
            stores.pass(&l1, &l2, label, &name)
        }
        PassOver::EachHolder { agent } => Arc::new(PerHolder { stores, agent }),
    })
}

/// Who judges the candidates.
enum Judge {
    Reviewer(DynReviewer),
    Delegate(Delegate),
}

/// The stores and the judge, before they are narrowed to one scope.
struct Stores {
    l1: DynSiMemory,
    l2: DynMemoryScopes,
    evidence: DynEvidenceScopes,
    lesson_settings: LessonSettings,
    label_key: Vec<u8>,
    judge: Judge,
}

impl Stores {
    /// The pass over one L1 scope, filed as `label`, and one L2 scope. `name` tells a delegate's
    /// passes apart.
    fn pass(&self, l1: &Scope, l2: &MemoryScope, label: String, name: &str) -> DynPromotionPass {
        let evidence = self.evidence.open(l2);
        let lessons = self.l2.open(l2);
        match &self.judge {
            Judge::Reviewer(reviewer) => Arc::new(BuiltinPass::new(
                self.l1.clone(),
                l1.clone(),
                label,
                evidence,
                lessons,
                reviewer.clone(),
            )),
            Judge::Delegate(delegate) => {
                let local = PassLocal::new(
                    self.l1.clone(),
                    l1.clone(),
                    label,
                    evidence,
                    lessons.clone(),
                );
                let settings = self.lesson_settings.clone();
                Arc::new(A2aPass::new(local, lessons, settings, delegate.clone()).scope_label(name))
            }
        }
    }
}

/// The pass over every verified holder's memory, one holder after the other.
///
/// It lists L1's scopes at each run, so a person who came since the last one is there, and passes
/// over a calling server's scopes, whose L2 scope only a deployment can configure. The input's
/// audience is not used: each scope has its own. Neither is what must agree by its policy: one
/// holder's chats are the separate sources here ([`Sources::Conversations`]). A holder whose pass fails does not stop the
/// others; the run then answers the first error, so the watermark stays and every pass is made
/// again (each is idempotent).
struct PerHolder {
    stores: Stores,
    agent: String,
}

#[async_trait]
impl PromotionPass for PerHolder {
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
        let mut out = PassReport::new(0, input.next_watermark());
        let mut failed = None;
        for scope in self.stores.l1.scopes().await? {
            let Some(l2) = scope.memory_scope() else {
                continue;
            };
            let mut input = input.clone();
            // A holder has one L1 scope, so their chats are what must agree, never two scopes.
            input.policy = input.policy.sources(Sources::Conversations);
            input.audience = match scope.kind() {
                Kind::Agent => scope.audience(),
                Kind::Repository(repository) => Audience::new(repository.key()),
            };
            // The label is keyed, so a delegate learns no holder from the name of the pass.
            let label = l1_label_of(&self.stores.label_key, &scope, &self.agent);
            let pass = self.stores.pass(&scope, &l2, label.clone(), &label);
            match pass.run(&input).await {
                Ok(report) => {
                    out.evidence_submitted += report.evidence_submitted;
                    out.promoted.extend(report.promoted);
                    out.rejected.extend(report.rejected);
                    out.deferred.extend(report.deferred);
                }
                Err(error) => {
                    // Never whose memory it was: a scope names a person.
                    tracing::warn!(
                        class = ?error.class(),
                        error = %adam_error::report(&error),
                        "the promotion pass failed for one memory; the others go on"
                    );
                    failed.get_or_insert(error);
                }
            }
        }
        failed.map_or(Ok(out), Err)
    }
}
