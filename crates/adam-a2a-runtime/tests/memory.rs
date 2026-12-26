//! `memory/v1` on the A2A backend. The catalog suite runs across the wire: each call is a message
//! with an assertion made for it, so the person is the one the gate verified and nobody else. Then
//! what is refused before the catalog is asked.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use a2a::{Message, Part, Role, TaskState};
use adam_a2a::{BackendError, Caller, IDENTITY_EXTENSION, MEMORY_EXTENSION, TaskBackend};
use adam_a2a_runtime::{MemoryPages, RuntimeTaskBackend, context_of_conversation};
use adam_core::{DynStore, MemoryStore, RunId, RunQuery};
use adam_llm_agent::LlmAgent;
use adam_memory::{
    AttemptDraft, AttemptId, CatalogEntry, CatalogPage, CatalogQuery, DynMemoryCatalog,
    InProcessCatalog, InProcessSiMemory, MemoryCatalog, MemoryError, MemoryResult, Place,
    PlaceSummary, ProjectRole, Provenance, Reader, Scope, Scrubber, Settings, SiMemory as _,
    StatedMembers, StoreCatalog, Tier,
};
use adam_memory_testkit::{CatalogHarness, catalog_entry};
use adam_model::{DynModel, MockModel};
use adam_person::testkit::{ManualClock, Minter, StaticKeys, claims};
use adam_person::{PersonGate, PersonMode, Project};
use adam_runtime::{BroadcastSink, Runtime};
use async_trait::async_trait;
use serde_json::{Value, json};

const ISS: &str = "https://orchestrator.example.test";
const AUD: &str = "https://agent.example.test/.well-known/agent-card.json";
const IAT: i64 = 1_800_000_000;

fn minter() -> Minter {
    Minter::new("k1", std::array::from_fn(|i| u8::try_from(i).unwrap()))
}

/// The orchestrator: one server that speaks for many people.
fn server() -> Caller {
    Caller::new("token-0").with_extensions([MEMORY_EXTENSION, IDENTITY_EXTENSION])
}

/// A message that carries `call`, and an assertion for `person` bound to it.
fn message(call: Value, person: Option<&str>) -> Message {
    let mut message = Message::new(Role::User, vec![Part::text("memory")]);
    message.message_id = format!("m-{}", RunId::new());
    let mut metadata = HashMap::from([(MEMORY_EXTENSION.to_owned(), call)]);
    if let Some(person) = person {
        let claims = claims(ISS, AUD, person, "thread-1", &message.message_id, IAT, 300);
        let assertion = json!({ "assertion": minter().mint(&claims) });
        metadata.insert(IDENTITY_EXTENSION.to_owned(), assertion);
    }
    message.metadata = Some(metadata);
    message
}

struct Rig {
    backend: RuntimeTaskBackend,
    store: DynStore,
}

impl Rig {
    fn new(catalog: Option<DynMemoryCatalog>, mode: Option<PersonMode>) -> Self {
        let store: DynStore = Arc::new(MemoryStore::new());
        let model: DynModel = Arc::new(MockModel::new());
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store.clone())
            .agent(LlmAgent::builder("scribe", model, "m").build())
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let mut backend = RuntimeTaskBackend::new(runtime, events, "scribe".to_owned());
        if let Some(mode) = mode {
            backend = backend.with_person_gate(Arc::new(PersonGate::with_clock(
                mode,
                ISS,
                AUD,
                Arc::new(StaticKeys::new(minter().key_set())),
                ManualClock::at(IAT + 10),
            )));
        }
        if let Some(catalog) = catalog {
            backend = backend.with_memory(MemoryPages::new(catalog));
        }
        Self { backend, store }
    }

    async fn send(&self, who: Caller, message: Message) -> Result<Value, BackendError> {
        let task = self.backend.submit(who, message, None, None).await?;
        assert_eq!(task.status.state, TaskState::Completed);
        let artifact = &task.artifacts.unwrap()[0];
        assert_eq!(artifact.name.as_deref(), Some("memory"));
        Ok(serde_json::to_value(&artifact.parts[0]).unwrap()["data"].clone())
    }

    async fn call(&self, person: &str, call: Value) -> Result<Value, BackendError> {
        self.send(server(), message(call, Some(person))).await
    }
}

/// The catalog as a client sees it: every call goes through the backend and its JSON.
struct OverTheWire(Rig);

fn read<T: serde::de::DeserializeOwned>(answer: &Value, member: &str) -> T {
    serde_json::from_value(answer[member].clone()).unwrap()
}

/// The refusals the contract tells apart, as the port's.
fn refusal(error: &BackendError) -> MemoryError {
    let no_place = MemoryError::PlaceNotFound.to_string();
    match error {
        BackendError::InvalidParams(text) if *text == no_place => MemoryError::PlaceNotFound,
        BackendError::InvalidParams(_) => MemoryError::BadCursor,
        BackendError::UnsupportedOperation(_) => MemoryError::ForgetDenied,
        other => panic!("not a refusal of the contract: {other}"),
    }
}

impl OverTheWire {
    async fn call(&self, reader: &Reader, call: Value) -> MemoryResult<Value> {
        let answer = self.0.call(reader.as_str(), call).await;
        answer.map_err(|error| refusal(&error))
    }
}

#[async_trait]
impl MemoryCatalog for OverTheWire {
    async fn places(&self, reader: &Reader, agents: &[String]) -> MemoryResult<Vec<PlaceSummary>> {
        let call = json!({"op": "places", "agents": agents});
        Ok(read(&self.call(reader, call).await?, "places"))
    }
    async fn list(
        &self,
        reader: &Reader,
        place: &Place,
        query: &CatalogQuery,
    ) -> MemoryResult<CatalogPage> {
        let mut call = json!(query);
        call["op"] = json!("list");
        call["place"] = json!(place);
        Ok(serde_json::from_value(self.call(reader, call).await?).unwrap())
    }
    async fn forget(&self, reader: &Reader, place: &Place, id: &str) -> MemoryResult<bool> {
        let call = json!({"op": "forget", "place": place, "id": id});
        Ok(read(&self.call(reader, call).await?, "forgotten"))
    }
    async fn forget_all(&self, reader: &Reader, place: &Place) -> MemoryResult<u64> {
        let call = json!({"op": "forgetAll", "place": place});
        Ok(read(&self.call(reader, call).await?, "forgotten"))
    }
}

struct Served(InProcessCatalog);

#[async_trait]
impl CatalogHarness for Served {
    fn catalog(&self) -> DynMemoryCatalog {
        let rig = Rig::new(Some(Arc::new(self.0.clone())), Some(PersonMode::Required));
        Arc::new(OverTheWire(rig))
    }
    async fn put(&self, person: &Reader, place: &Place, entry: CatalogEntry) -> String {
        CatalogHarness::put(&self.0, person, place, entry).await
    }
    async fn set_member(&self, project: &str, person: &Reader, role: Option<ProjectRole>) {
        CatalogHarness::set_member(&self.0, project, person, role).await;
    }
}

async fn served() -> Served {
    Served(InProcessCatalog::default())
}

adam_memory_testkit::catalog_conformance!(super::served);

/// One entry of ada's.
async fn adas() -> InProcessCatalog {
    let catalog = InProcessCatalog::default();
    let entry = catalog_entry(Tier::Local, "the build was cold", 1);
    catalog
        .put(&Reader::new("ada"), &Place::Person, entry)
        .await;
    catalog
}

fn rig(catalog: &InProcessCatalog, mode: Option<PersonMode>) -> Rig {
    Rig::new(Some(Arc::new(catalog.clone())), mode)
}

fn invalid(error: BackendError, says: &str) {
    match error {
        BackendError::InvalidParams(text) => assert!(text.contains(says), "{text}"),
        other => panic!("not invalid params: {other}"),
    }
}

/// Nobody verified means nobody's memory: no gate, a gate that is off, and an `optional` one that
/// was sent no assertion.
#[tokio::test]
async fn a_call_with_no_verified_person_is_refused_in_every_mode() {
    let catalog = adas().await;
    for mode in [None, Some(PersonMode::Off), Some(PersonMode::Optional)] {
        let rig = rig(&catalog, mode);
        for op in ["places", "list", "forgetAll"] {
            let call = json!({"op": op, "place": {"kind": "person"}});
            let refused = rig.send(server(), message(call, None)).await.unwrap_err();
            invalid(refused, "verified person");
        }
    }
    // An assertion does not help where nothing checks it.
    let unchecked = rig(&catalog, None);
    let call = json!({"op": "places"});
    invalid(
        unchecked.call("ada", call.clone()).await.unwrap_err(),
        "verified person",
    );
    // A verified call to a `required` gate is answered.
    let checked = rig(&catalog, Some(PersonMode::Required));
    let answer = checked.call("ada", call).await.unwrap();
    assert_eq!(answer["places"][0]["count"], 1);
}

/// A project is open to who the assertion of the call says is in it, with that role, and to nobody
/// for another project or without it.
#[tokio::test]
async fn a_project_is_open_to_who_the_assertion_says_is_in_it() {
    let l1 = InProcessSiMemory::new(Settings::new(Scrubber::new(str::to_owned)));
    let place = Place::Project("p-1".to_owned());
    for root in ["one", "two"] {
        let run = RunId::new();
        let from = Provenance::new(run, "token-0:c-1")
            .person("ada")
            .agent("scribe");
        let draft = AttemptDraft::new(root, AttemptId::for_call(run, "call"), from);
        let scope = Scope::of(&Reader::new("ada"), &place);
        l1.record(&scope, draft).await.unwrap();
    }
    let catalog = StoreCatalog::new()
        .l1(Arc::new(l1))
        .members(Arc::new(StatedMembers));
    let rig = Rig::new(Some(Arc::new(catalog)), Some(PersonMode::Required));
    let call = async |person: &str, project: Option<(&str, adam_person::ProjectRole)>, op: &str| {
        let call = json!({"op": op, "place": place});
        let mut message = message(call, Some(person));
        let mut claims = claims(ISS, AUD, person, "thread-1", &message.message_id, IAT, 300);
        claims.project = project.map(|(id, role)| Project {
            id: id.to_owned(),
            role,
            memory: None,
        });
        let assertion = json!({ "assertion": minter().mint(&claims) });
        let metadata = message.metadata.as_mut().unwrap();
        metadata.insert(IDENTITY_EXTENSION.to_owned(), assertion);
        rig.send(server(), message).await
    };
    let role = adam_person::ProjectRole::Member;
    for (person, project) in [("ada", None), ("ada", Some(("p-2", role)))] {
        for op in ["list", "forgetAll"] {
            invalid(
                call(person, project, op).await.unwrap_err(),
                "no such place",
            );
        }
    }
    let member = Some(("p-1", role));
    let page = call("ben", member, "list").await.unwrap();
    assert_eq!(page["entries"].as_array().unwrap().len(), 2, "{page}");
    assert_eq!(page["entries"][0]["canForget"], false);
    let page = call("ada", member, "list").await.unwrap();
    assert_eq!(page["entries"][0]["canForget"], true);
    let gone = call("ben", member, "forgetAll").await.unwrap();
    assert_eq!(gone["forgotten"], 0);
    let owner = Some(("p-1", adam_person::ProjectRole::Owner));
    let gone = call("eve", owner, "forgetAll").await.unwrap();
    assert_eq!(gone["forgotten"], 2);
}

/// An assertion is for one message: the same one on another message is refused, and so is one that
/// somebody else signed.
#[tokio::test]
async fn an_assertion_of_another_message_or_signer_reads_nothing() {
    let catalog = adas().await;
    let rig = rig(&catalog, Some(PersonMode::Optional));
    let call = json!({"op": "list", "place": {"kind": "person"}});
    let mut replayed = message(call.clone(), Some("ada"));
    replayed.message_id = "m-other".to_owned();
    assert!(rig.send(server(), replayed).await.is_err());

    let mut forged = message(call, Some("ada"));
    let claims = claims(ISS, AUD, "ada", "thread-1", &forged.message_id, IAT, 300);
    let token = Minter::new("k1", [7; 32]).mint(&claims);
    let metadata = forged.metadata.as_mut().unwrap();
    metadata.insert(IDENTITY_EXTENSION.to_owned(), json!({"assertion": token}));
    assert!(rig.send(server(), forged).await.is_err());
}

/// A call says what it wants and never for whom; a word it does not know is refused, not ignored.
#[tokio::test]
async fn a_malformed_call_is_refused_and_deletes_nothing() {
    let catalog = adas().await;
    let rig = rig(&catalog, Some(PersonMode::Required));
    let person = json!({"kind": "person"});
    for (call, says) in [
        (json!({}), "`op` is"),
        (json!("places"), "`op` is"),
        (json!({"op": "purge"}), "`op` is"),
        (json!({"op": "places", "person": "ada"}), "`places` takes"),
        (json!({"op": "list"}), "`place` is"),
        (
            json!({"op": "list", "place": {"kind": "everyone"}}),
            "`place` is",
        ),
        (
            json!({"op": "list", "place": person, "person": "ada"}),
            "`list` takes",
        ),
        (json!({"op": "forget", "place": person}), "`forget` takes"),
        (
            json!({"op": "forgetAll", "place": person, "tier": "local"}),
            "`forgetAll` takes",
        ),
    ] {
        invalid(rig.call("ada", call).await.unwrap_err(), says);
    }
    let answer = rig.call("ada", json!({"op": "places"})).await.unwrap();
    assert_eq!(answer["places"][0]["count"], 1);
}

/// With the setting off, without the activation, or on a task, a call is refused; and no call, taken
/// or refused, ever starts a run.
#[tokio::test]
async fn a_call_that_cannot_be_honoured_is_never_read_as_a_message() {
    let catalog = adas().await;
    let off = Rig::new(None, Some(PersonMode::Required));
    let call = json!({"op": "places"});
    invalid(
        off.call("ada", call.clone()).await.unwrap_err(),
        "not enabled",
    );

    let on = rig(&catalog, Some(PersonMode::Required));
    let quiet = Caller::new("token-0").with_extensions([IDENTITY_EXTENSION]);
    let sent = on.send(quiet, message(call.clone(), Some("ada"))).await;
    invalid(sent.unwrap_err(), "not activated");
    let task = Some(RunId::new().to_string());
    let sent = message(call.clone(), Some("ada"));
    let on_a_task = on.backend.submit(server(), sent, task, None).await;
    invalid(on_a_task.unwrap_err(), "names no task");
    on.call("ada", call).await.unwrap();

    let everything = adam_core::ConversationScope::Prefix(String::new());
    for rig in [off, on] {
        let query = RunQuery::new("scribe", everything.clone(), 10);
        assert!(rig.store.list_runs(&query).await.unwrap().is_empty());
    }
}

struct Broken;

fn failed() -> MemoryError {
    MemoryError::backend(std::io::Error::other("the password of db-7"))
}

#[async_trait]
impl MemoryCatalog for Broken {
    async fn places(&self, _: &Reader, _: &[String]) -> MemoryResult<Vec<PlaceSummary>> {
        Err(failed())
    }
    async fn list(&self, _: &Reader, _: &Place, _: &CatalogQuery) -> MemoryResult<CatalogPage> {
        Err(failed())
    }
    async fn forget(&self, _: &Reader, _: &Place, _: &str) -> MemoryResult<bool> {
        Err(failed())
    }
    async fn forget_all(&self, _: &Reader, _: &Place) -> MemoryResult<u64> {
        Err(failed())
    }
}

/// A store that fails is something to try again, and what it said stays here.
#[tokio::test]
async fn a_failing_store_is_unavailable_and_says_nothing_of_itself() {
    let rig = Rig::new(Some(Arc::new(Broken)), Some(PersonMode::Required));
    let failed = rig.call("ada", json!({"op": "places"})).await.unwrap_err();
    assert!(
        matches!(failed, BackendError::Unavailable { .. }),
        "{failed:?}"
    );
    assert!(!format!("{failed:?}").contains("password"), "{failed:?}");
}

#[test]
fn a_stored_conversation_is_opened_by_its_context() {
    let opened = context_of_conversation("token-0:ctx-1");
    assert_eq!(opened.as_deref(), Some("ctx-1"));
    assert_eq!(context_of_conversation("a run of nobody's"), None);
}
