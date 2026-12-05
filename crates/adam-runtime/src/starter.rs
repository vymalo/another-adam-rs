//! Root runs a step may start: the scheduler's firings (ADR 0060, decision 2).

use adam_core::RunId;

use crate::agent::Inbound;
use crate::runtime::{Runtime, RuntimeError};

/// The conversations a [`RunStarter`] may start runs in: those of schedules and their firings.
pub const SCHEDULE_CONVERSATION_PREFIX: &str = "adam.schedule:";

/// The first characters of the **context** (the part after the first `:`) of a conversation that
/// [`RunStarter::start_owned_firing`] may start a run in: `<subject>:schedule/<id>@<due>`, the
/// conversation of a firing of a schedule a caller made (`schedules/v1`), which that caller's
/// `ListTasks` and `GetTask` then serve.
pub const OWNED_FIRING_CONTEXT_PREFIX: &str = "schedule/";

/// The key of a message's `context` that says **nobody answers this run**, with the value `true`:
/// a firing of a schedule carries it (ADR 0060), and an agent's child runs inherit it with the
/// other protected keys (`adam_llm_agent::PROTECTED_CONTEXT_KEYS`), so a subagent of a firing,
/// which has no conversation of its own, knows it too.
pub const UNATTENDED_CONTEXT_KEY: &str = "adam.unattended";

/// The right of a step to start **root** runs, as an owned, cloneable handle.
///
/// [`Ctx::run_starter`](crate::Ctx::run_starter) makes one from the runtime that is stepping the
/// run. It offers [`Runtime::start_with_id`] and nothing else, and only in conversations under
/// [`SCHEDULE_CONVERSATION_PREFIX`], so a step can neither open a run in a person's conversation
/// nor deliver into one (as [`ChildStarter`](crate::ChildStarter) is bound to its parent).
///
/// The namespace is a convention: a custom authenticator whose subject is `adam.schedule` would
/// map that subject's conversations into it, so none should be given that subject.
///
/// It is transient: a step gets a new one, and holding on to it past the step keeps the runtime
/// alive.
#[derive(Clone)]
pub struct RunStarter {
    runtime: Runtime,
}

impl std::fmt::Debug for RunStarter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunStarter").finish_non_exhaustive()
    }
}

impl RunStarter {
    pub(crate) fn new(runtime: Runtime) -> Self {
        Self { runtime }
    }

    /// Start a run of `agent` under `id` in `conversation_id`: exactly [`Runtime::start_with_id`],
    /// so it is idempotent (`false` when a run with `id` exists, and `input` is then ignored) and
    /// never delivers into another run.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::ForeignConversation`] for a conversation not under
    /// [`SCHEDULE_CONVERSATION_PREFIX`], before anything is read or written;
    /// [`RuntimeError::ConversationBusy`] when the conversation has an open run under another id;
    /// [`RuntimeError::UnknownAgent`]; and the store's errors.
    pub async fn start_with_id(
        &self,
        id: RunId,
        agent: &str,
        input: Inbound,
        conversation_id: &str,
    ) -> Result<bool, RuntimeError> {
        if !conversation_id.starts_with(SCHEDULE_CONVERSATION_PREFIX) {
            return Err(RuntimeError::ForeignConversation {
                conversation_id: conversation_id.to_owned(),
            });
        }
        self.runtime
            .start_with_id(id, agent, input, Some(conversation_id))
            .await
    }

    /// Start a run of `agent` under `id` in a conversation **a person owns** (`<subject>:<context>`,
    /// the form an A2A backend gives a caller's tasks), for a firing of a schedule that person made:
    /// exactly [`Runtime::start_with_id`], so it is idempotent. Only a conversation whose context
    /// begins with [`OWNED_FIRING_CONTEXT_PREFIX`] is allowed, so a step still cannot open a run in
    /// the context a person chose for a conversation of their own.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::ForeignConversation`] for any other conversation, before anything is read or
    /// written; otherwise as [`start_with_id`](Self::start_with_id).
    pub async fn start_owned_firing(
        &self,
        id: RunId,
        agent: &str,
        input: Inbound,
        conversation_id: &str,
    ) -> Result<bool, RuntimeError> {
        let allowed = conversation_id
            .split_once(':')
            .is_some_and(|(subject, context)| {
                !subject.is_empty()
                    && context.starts_with(OWNED_FIRING_CONTEXT_PREFIX)
                    && context.len() > OWNED_FIRING_CONTEXT_PREFIX.len()
            });
        if !allowed {
            return Err(RuntimeError::ForeignConversation {
                conversation_id: conversation_id.to_owned(),
            });
        }
        self.runtime
            .start_with_id(id, agent, input, Some(conversation_id))
            .await
    }
}
