//! `memory/v1`: a person sees and deletes what agents learned with them.
//!
//! * A message that **activated** the extension carries `metadata[<URI>] = {"op": "places" | "list" |
//!   "forget" | "forgetAll", ..}` and **starts no run**. The answer is a task that is already
//!   `completed`, with one artifact named `memory` whose data part is the result. It is not stored,
//!   so `GetTask` does not return it.
//! * The person is the one the gate verified for **this** message
//!   ([`with_person_gate`](crate::RuntimeTaskBackend::with_person_gate)): a call with no verified
//!   person is refused, whatever the mode, and so is a member that names one. Nothing of an earlier
//!   call is kept, so what a person may read is asked of the catalog each time.
//! * A project is served to who is in it: the assertion of the call names it with their role. A call
//!   with no project, or for another one, is told that there is no such place.
//! * A metadata member under the URI that is not honoured (the deployment has the extension off, or
//!   the request did not activate it) is refused, never read as a plain message.
//!
//! The operations and their rules: `docs/reference/memory-v1.md`.

use a2a::Task;
use adam_a2a::{BackendError, Caller, MEMORY_EXTENSION};
use adam_error::{Classify, ErrorClass};
use adam_memory::{CatalogQuery, DynMemoryCatalog, MemoryError, Place, ProjectRole, Reader};
use adam_person::VerifiedPerson;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::convert::decode_conversation;
use crate::verified_person::Said;

/// The context of an answer to a message that names none, and the name of its artifact.
const ANSWER: &str = "memory";

/// What a deployment that turned `memory/v1` on serves: one [`MemoryCatalog`](adam_memory::MemoryCatalog).
#[derive(Clone)]
pub struct MemoryPages {
    catalog: DynMemoryCatalog,
}

impl std::fmt::Debug for MemoryPages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemoryPages").finish_non_exhaustive()
    }
}

/// The context a client opens a stored conversation with; `None` for a conversation that no A2A
/// client started. For [`StoreCatalog::open_as`](adam_memory::StoreCatalog::open_as): the stored id
/// also names the calling server, which a person has no use for.
#[must_use]
pub fn context_of_conversation(conversation: &str) -> Option<String> {
    decode_conversation(conversation).map(|(_, context)| context)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Places {
    #[serde(default)]
    agents: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OneEntry {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

impl MemoryPages {
    /// Serve `catalog`.
    pub fn new(catalog: DynMemoryCatalog) -> Self {
        Self { catalog }
    }

    /// Answer a message that names the extension.
    pub(crate) async fn call(
        &self,
        caller: &Caller,
        said: &Said,
        entry: &Value,
        context_id: Option<&str>,
    ) -> Result<Task, BackendError> {
        if !caller.has_extension(MEMORY_EXTENSION) {
            return Err(BackendError::InvalidParams(
                "memory/v1 is not activated by this request".into(),
            ));
        }
        let Some(person) = said.as_ref().and_then(Option::as_ref) else {
            return Err(BackendError::InvalidParams(
                "memory/v1 needs a verified person: activate identity/v1 and send an assertion"
                    .into(),
            ));
        };
        let reader = reader(person);
        let mut takes = entry.as_object().cloned().unwrap_or_default();
        let op = takes.remove("op");
        let (summary, data) = match op.as_ref().and_then(Value::as_str) {
            Some("places") => {
                let Places { agents } = read(takes, "`places` takes `agents`, a list of ids")?;
                let places = self
                    .catalog
                    .places(&reader, &agents)
                    .await
                    .map_err(refuse)?;
                (
                    format!("{} place(s).", places.len()),
                    json!({ "places": places }),
                )
            }
            Some("list") => {
                let place = place(&mut takes)?;
                let query: CatalogQuery = read(
                    takes,
                    "`list` takes `place`, `tier`, `search`, `conversation`, `cursor` and `limit`",
                )?;
                let page = self
                    .catalog
                    .list(&reader, &place, &query)
                    .await
                    .map_err(refuse)?;
                (format!("{} entries.", page.entries.len()), json!(page))
            }
            Some("forget") => {
                let place = place(&mut takes)?;
                let OneEntry { id } = read(takes, "`forget` takes `place` and `id`")?;
                let gone = self
                    .catalog
                    .forget(&reader, &place, &id)
                    .await
                    .map_err(refuse)?;
                let summary = if gone { "Forgotten." } else { "No such entry." };
                (summary.to_owned(), json!({ "forgotten": gone }))
            }
            Some("forgetAll") => {
                let place = place(&mut takes)?;
                let Nothing {} = read(takes, "`forgetAll` takes `place`")?;
                let gone = self
                    .catalog
                    .forget_all(&reader, &place)
                    .await
                    .map_err(refuse)?;
                (format!("{gone} forgotten."), json!({ "forgotten": gone }))
            }
            _ => {
                return Err(BackendError::InvalidParams(
                    "`op` is places, list, forget or forgetAll".into(),
                ));
            }
        };
        Ok(crate::schedules::answer(
            context_id.unwrap_or(ANSWER),
            ANSWER,
            &summary,
            data,
        ))
    }
}

/// The person as the catalog knows them: with the project their assertion names, and what they are
/// in it. Nothing else of a project is ever known here.
fn reader(person: &VerifiedPerson) -> Reader {
    let reader = Reader::new(&person.sub);
    let Some(project) = &person.project else {
        return reader;
    };
    let role = match project.role {
        adam_person::ProjectRole::Owner => ProjectRole::Owner,
        adam_person::ProjectRole::Manager => ProjectRole::Manager,
        adam_person::ProjectRole::Member => ProjectRole::Member,
    };
    reader.member_of(&project.id, role)
}

/// The members that are left, as `T`; one it does not know is refused, a person's name with it.
fn read<T: DeserializeOwned>(members: Map<String, Value>, takes: &str) -> Result<T, BackendError> {
    serde_json::from_value(Value::Object(members))
        .map_err(|_| BackendError::InvalidParams(takes.to_owned()))
}

fn place(members: &mut Map<String, Value>) -> Result<Place, BackendError> {
    members
        .remove("place")
        .and_then(|place| serde_json::from_value(place).ok())
        .ok_or_else(|| {
            BackendError::InvalidParams(
                "`place` is {\"kind\": \"person\"}, or \"project\" or \"agent\" with an `id`"
                    .into(),
            )
        })
}

/// A refusal as the A2A error. What the store said of its own failure is logged by its class alone.
fn refuse(error: MemoryError) -> BackendError {
    match error.class() {
        ErrorClass::Invalid | ErrorClass::NotFound => {
            BackendError::InvalidParams(error.to_string())
        }
        ErrorClass::Rejected => BackendError::UnsupportedOperation(error.to_string()),
        class => {
            tracing::warn!(?class, "a memory call failed in the store");
            BackendError::unavailable("the memory store did not answer")
        }
    }
}
