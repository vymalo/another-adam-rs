//! The coder's L1 self-improvement memory (ADR 0081): the folder `SI_MEMORY_DIR` names, opened with
//! the folder adapter and given to the agent's definition, so a run whose `si_memory:` key and
//! `SI_MEMORY` both allow one is offered `si_recall` and `si_record` as the lazy `memory` group.
//!
//! Built as `bin/adam-agent` builds its own, over the same variables and with the same rules: the
//! folder is the deployment's L1, its key is the agent (`AGENT_NAME`), the caller is the sender of
//! the message (the A2A conversation id is `<subject>:<context id>`), and what is written is
//! scrubbed of this process's secrets by the coder's redactor. The deployment's L2 (`MEMORY_URL`)
//! is the store the coder already built for a repository's approved lessons: the same
//! [`LessonMemory`], not a second connection, is added to the handle so `si_recall` shows the
//! audience's lessons after the L1 problems. The handle also asks for the outcome observer: a
//! check `run_checks` runs stamps the attempts the run recorded before it (a success when it
//! passed, a failure when it failed and did not fail on the base too).

use std::path::Path;
use std::sync::Arc;

use adam::{AgentDef, SiMemoryCeiling};

use crate::AGENT_NAME;
use crate::redact::Redactor;
use crate::tools::LessonMemory;

/// `def` with the deployment's memory applied: the ceiling `SI_MEMORY` sets and, when the ceiling
/// and the folder's own `si_memory:` key leave it on and `dir` names a folder that opens, the
/// handle that offers the two tools.
///
/// L1 is on by default: `serve` passes the folder `SI_MEMORY_DIR` names or else the default state
/// directory's ([`adam_service::default_si_memory_dir`]), which this opens and creates when it is
/// missing.
///
/// Fail closed on the side of the run (ADR 0081 decision 12): `None`, or a ceiling of `off`,
/// leaves the definition without a handle, so the tool list is what it was; a folder that cannot be
/// opened is a warning and the run goes on without a memory, except a folder another process holds
/// ([`adam_memory::MemoryError::Locked`]): an agent is a single main process, so that is an error
/// (class `Invalid`, exit 78) and the process does not start. A bad `SI_MEMORY` never gets here: it
/// is exit 78 when the configuration is read.
///
/// # Errors
///
/// [`adam_memory::MemoryError::Locked`] when another process holds the folder.
pub fn with_si_memory(
    def: AgentDef,
    ceiling: SiMemoryCeiling,
    dir: Option<&Path>,
    redactor: &Redactor,
    l2: Option<&LessonMemory>,
) -> Result<AgentDef, adam_memory::MemoryError> {
    with_si_memory_parts(def, ceiling, dir, redactor, l2).map(|(def, _)| def)
}

/// [`with_si_memory`], and the L1 it opened: what the promotion pass reads (ADR 0096). `None` when
/// the run holds no L1 (off, no folder, or a folder that did not open).
///
/// # Errors
///
/// [`adam_memory::MemoryError::Locked`] when another process holds the folder.
pub fn with_si_memory_parts(
    def: AgentDef,
    ceiling: SiMemoryCeiling,
    dir: Option<&Path>,
    redactor: &Redactor,
    l2: Option<&LessonMemory>,
) -> Result<(AgentDef, Option<adam_memory::DynSiMemory>), adam_memory::MemoryError> {
    let def = def.si_memory_ceiling(ceiling);
    if !def.si_memory().is_on() {
        return Ok((def, None));
    }
    let Some(dir) = dir else {
        tracing::info!("no folder for the self-improvement memory (L1): runs go on without it");
        return Ok((def, None));
    };
    let scrub = {
        let redactor = redactor.clone();
        adam_memory::Scrubber::new(move |text: &str| redactor.scrub(text).into_owned())
    };
    let memory = match adam_memory::FolderSiMemory::open(dir, adam_memory::Settings::new(scrub)) {
        Ok(memory) => Arc::new(memory),
        Err(error @ adam_memory::MemoryError::Locked { .. }) => return Err(error),
        Err(error) => {
            tracing::warn!(%error, dir = %dir.display(), "the self-improvement memory's folder cannot be opened; runs go on without it");
            return Ok((def, None));
        }
    };
    let l1: adam_memory::DynSiMemory = memory.clone();
    // The outcome observer (ADR 0081 decision 7): `run_checks` reports each check it runs, and the
    // attempts the run recorded before it are stamped from that, never from the model's words.
    let mut handle = adam_llm_agent::SiMemoryHandle::new(
        memory,
        adam_memory::Scope::agent(AGENT_NAME, "-", AGENT_NAME),
        |ctx: &adam_llm_agent::ToolCtx| {
            ctx.conversation_id()
                .and_then(|id| id.split_once(':'))
                .map(|(subject, _)| subject.to_owned())
                .filter(|subject| !subject.is_empty())
                .unwrap_or_else(|| "-".to_owned())
        },
    );
    handle = handle.with_outcomes();
    if let Some(l2) = l2 {
        handle = handle.with_l2(l2.memory(), adam_memory::Audience::new(AGENT_NAME));
    }
    tracing::info!(dir = %dir.display(), l2 = l2.is_some(), "the self-improvement memory (L1) is on");
    Ok((def.si_memory_handle(handle), Some(l1)))
}
