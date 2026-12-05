//! [`build_pass`]: the promotion pass a deployment configured (`MEMORY_PROMOTION`, ADR 0096
//! decision 7), built from its settings and the stores its binary holds.
//!
//! Both binaries call it, so they cannot drift: `builtin` is a [`BuiltinPass`] judged by the
//! reviewer the binary gives, `a2a` is an [`A2aPass`] over the delegate the settings name. Either
//! way the L1 half and the pure rule are [`PassLocal`]'s.
//!
//! **Evidence is process-local.** No durable `Evidence` adapter exists yet, so the pass files its
//! evidence in an [`InProcessEvidence`] that lives as long as the process. One process is one L1
//! scope: under the default policy (`min_l1_scopes` of two) a lone process finds no candidate, and
//! a restart forgets what it filed (the first pass after it resubmits every problem of L1, an
//! upsert). Judging across processes needs a shared evidence store, which is the next slice.

use std::sync::Arc;

use adam_memory::{
    BuiltinPass, DynEvidence, DynMemory, DynPromotionPass, DynReviewer, DynSiMemory,
    EvidenceSettings, InProcessEvidence, LessonSettings, MemoryScope, PassLocal, Scope, l1_label,
};
use adam_schedule::{PromotionMode, PromotionSettings};
use thiserror::Error;

use crate::{A2aPass, ConfigError, Delegate};

/// What a pass is built over: this process's L1 and the L2 lessons.
#[derive(Clone)]
pub struct PassParts {
    /// This process's L1.
    pub l1: DynSiMemory,
    /// The L1 scope the pass reads (the agent's own).
    pub l1_scope: Scope,
    /// The L2 lessons: what is read to skip a lesson already served, and where approvals go.
    pub l2: DynMemory,
    /// What `l2` was built with: its scrubber and bounds also check a delegate's suggested text and
    /// scrub the evidence.
    pub lesson_settings: LessonSettings,
    /// The L2 scope, which names the in-process evidence's scope and the delegate's pass id.
    pub memory_scope: MemoryScope,
    /// The judge of the `builtin` pass.
    pub reviewer: DynReviewer,
    /// The L2 evidence the pass files its own in and reads every scope's from. `None`: a store of
    /// this process alone (see the module's note); a deployment with a shared evidence store gives
    /// it here.
    pub evidence: Option<DynEvidence>,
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
    let label = l1_label(&settings.label_key(), &parts.l1_scope);
    let evidence: DynEvidence = parts.evidence.unwrap_or_else(|| {
        Arc::new(InProcessEvidence::new(
            EvidenceSettings::new(parts.lesson_settings.scrubber.clone()),
            parts.memory_scope.clone(),
        ))
    });
    let local = PassLocal::new(
        parts.l1.clone(),
        parts.l1_scope.clone(),
        label.clone(),
        evidence.clone(),
        parts.l2.clone(),
    );
    match &settings.mode {
        PromotionMode::Builtin => Ok(Arc::new(BuiltinPass::new(
            parts.l1,
            parts.l1_scope,
            label,
            evidence,
            parts.l2,
            parts.reviewer,
        ))),
        PromotionMode::A2a { url, token } => {
            let delegate = Delegate::new(url, token.clone())?.timeout(settings.timeout);
            Ok(Arc::new(
                A2aPass::new(local, parts.l2, parts.lesson_settings, delegate)
                    .scope_label(parts.memory_scope.as_str()),
            ))
        }
        // `PromotionMode` is non-exhaustive: a mode this build does not know is not built.
        _ => Err(BuildError::UnknownMode),
    }
}
