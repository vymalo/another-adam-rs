//! `show` and `ui_catalog` against the web's real catalog (version 2, copied into
//! `tests/fixtures`, digest pinned), with the catalog arriving inline, from the cache, or read
//! again from a fake thread-tools endpoint; and what each does when it cannot have one.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_a2a_runtime::{
    CONTEXT_A2UI_RENDERER, CONTEXT_THREAD_TOOLS, CONTEXT_UI_CATALOG, CONTEXT_UI_REF,
};
use adam_llm_agent::{ToolCtx, ToolError, ToolOutput};
use adam_mcp::McpPolicy;
use adam_mcp_testkit::ThreadToolsServer;
use adam_runtime::NoopSink;
use adam_ui::{Catalog, Claimed, Ui, catalog_digest};
use serde_json::{Map, Value, json};

const CATALOG_ID: &str = "https://agents.vymalo.com/a2ui/catalogs/chat";
const FIXTURE: &str = include_str!("fixtures/catalog-v2.json");
const LOCK: &str = include_str!("fixtures/catalog-v2.lock.json");

/// The catalog as the web published it, with no `protocolVersion` (versions 2 to 8).
fn published() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

/// The catalog as a screen sends it now: a `ui-catalog/v2` document.
fn document() -> Value {
    let mut document = published();
    document["protocolVersion"] = json!("1.0");
    document
}

fn claimed() -> Claimed {
    let lock: Value = serde_json::from_str(LOCK).unwrap();
    Claimed {
        catalog_id: CATALOG_ID.to_owned(),
        version: u32::try_from(lock["version"].as_u64().unwrap()).unwrap(),
        digest: catalog_digest(&document()).unwrap(),
    }
}

/// Every whole number as a double, as an A2A server hands the metadata of a message over.
fn as_doubles(value: &Value) -> Value {
    match value {
        Value::Number(n) if n.is_i64() || n.is_u64() => json!(n.as_f64().unwrap()),
        Value::Array(items) => Value::Array(items.iter().map(as_doubles).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), as_doubles(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn reference(c: &Claimed) -> Value {
    json!({"catalogId": c.catalog_id, "version": c.version, "digest": c.digest})
}

/// The context of a message that carried the catalog inline.
fn inline_context(document: &Value, c: &Claimed) -> Map<String, Value> {
    json!({
        CONTEXT_UI_REF: reference(c),
        CONTEXT_A2UI_RENDERER: {"catalogIds": [c.catalog_id]},
        CONTEXT_UI_CATALOG: {
            "catalogId": c.catalog_id, "version": c.version, "digest": c.digest,
            "catalog": as_doubles(document)},
    })
    .as_object()
    .cloned()
    .unwrap()
}

/// The context of a message that only said which catalog is current, with a grant for the endpoint.
fn ref_context(c: &Claimed, grant: Option<(&str, &str, &str)>) -> Map<String, Value> {
    let mut context = json!({CONTEXT_UI_REF: reference(c), CONTEXT_A2UI_RENDERER: {"catalogIds": [c.catalog_id]}})
        .as_object()
        .cloned()
        .unwrap();
    if let Some((url, token, expires_at)) = grant {
        context.insert(
            CONTEXT_THREAD_TOOLS.into(),
            json!({"url": url, "token": token, "expiresAt": expires_at}),
        );
    }
    context
}

fn ctx(name: &str, call_id: &str, context: Map<String, Value>) -> ToolCtx {
    ToolCtx::detached(name, call_id, Arc::new(NoopSink)).with_context(context)
}

fn ui() -> Ui {
    Ui::new(McpPolicy::default())
}

fn tool(ui: &Ui, name: &str) -> adam_llm_agent::DynTool {
    ui.tools().get(name).cloned().unwrap()
}

fn future() -> &'static str {
    "2999-01-01T00:00:00Z"
}

fn text_of(result: Result<ToolOutput, ToolError>) -> ToolOutput {
    result.expect("an output, not an error")
}

// ---- the fixture is the web's catalog ----

#[test]
fn the_web_catalog_hashes_to_its_lock_and_every_component_compiles() {
    let c = claimed();
    let lock: Value = serde_json::from_str(LOCK).unwrap();
    assert_eq!(
        catalog_digest(&published()).unwrap(),
        lock["digest"],
        "adam's digest of the published file is the web's"
    );
    let catalog = Catalog::from_document(document(), &c).unwrap();
    assert_eq!(catalog.names(), "Choices, Column, Text");
    assert_eq!(catalog.version(), 2);
    assert!(
        catalog
            .component("Choices")
            .unwrap()
            .description()
            .contains("Ask the person")
    );
    // Even as doubles, the catalog is the same catalog.
    let doubles = Catalog::from_document(as_doubles(&document()), &c).unwrap();
    assert_eq!(doubles.digest(), c.digest);
    assert_eq!(doubles.document(), catalog.document());
}

// ---- the catalog a tool reads (`show` is the vehicle) ----

/// One `show` call of a text block on `context`: it needs the screen's catalog, so it says whether
/// one was found.
async fn shown(ui: &Ui, call: &str, context: Map<String, Value>) -> ToolOutput {
    text_of(
        tool(ui, "show")
            .call(
                &ctx("show", call, context),
                json!({"blocks": [{"component": "Text", "text": "x"}]}),
            )
            .await,
    )
}

// ---- refetch ----

async fn endpoint_with_catalog(document: &Value, c: &Claimed) -> ThreadToolsServer {
    let server = ThreadToolsServer::start(&["tok"]).await;
    server.set_catalog(Some((
        &c.catalog_id,
        u64::from(c.version),
        &c.digest,
        document.clone(),
    )));
    server
}

#[tokio::test]
async fn a_stale_digest_is_read_again_once_and_then_kept() {
    let c = claimed();
    let server = endpoint_with_catalog(&document(), &c).await;
    let ui = ui();
    let context = ref_context(&c, Some((&server.url("t1"), "tok", future())));

    for call in ["c1", "c2"] {
        let out = shown(&ui, call, context.clone()).await;
        assert!(!out.is_error, "the catalog was read: {}", out.content);
    }
    assert_eq!(
        server.catalog_requests(),
        [None],
        "one get_ui_catalog, with nothing to say it is unchanged; the second call used the cache"
    );
    assert_eq!(ui.cache().len(), 1);
    // The token went in the header and nowhere else.
    assert!(server.authorizations().iter().all(|a| a == "Bearer tok"));
}

/// A model turn asks nobody for the catalog: `show` is described with the screen's components once
/// this process holds the catalog, which a tool reading it (here `ui_catalog`) brings about. Before,
/// the description says to call `ui_catalog`, and no request is made for the sake of the description.
#[tokio::test]
async fn show_is_described_from_the_turn_after_the_catalog_was_read_and_no_turn_fetches_it() {
    use adam_llm_agent::{SourceCtx, ToolSource as _};

    let c = claimed();
    let server = endpoint_with_catalog(&document(), &c).await;
    let ui = ui();
    let context = ref_context(&c, Some((&server.url("t1"), "tok", future())));
    let described = |specs: &[adam_model::ToolSpec]| {
        specs
            .iter()
            .find(|s| s.name == "show")
            .unwrap()
            .description
            .clone()
    };
    let refine = |ui: &Ui| {
        let mut specs: Vec<_> = ui.tools().into_iter().map(|t| t.spec()).collect();
        let source = ui.source();
        let context = context.clone();
        async move {
            source
                .refine(&SourceCtx::detached(context), &mut specs)
                .await;
            specs
        }
    };

    // First turn: the process holds nothing, and nobody is asked.
    let first = described(&refine(&ui).await);
    assert!(!first.contains("The components of this screen"), "{first}");
    assert!(server.catalog_requests().is_empty());

    // The model reads the catalog (one request); the next turn's description lists its components.
    let listed = text_of(
        tool(&ui, "ui_catalog")
            .call(&ctx("ui_catalog", "c1", context.clone()), json!({}))
            .await,
    );
    assert!(!listed.is_error, "{}", listed.content);
    assert_eq!(server.catalog_requests().len(), 1);
    let second = described(&refine(&ui).await);
    assert!(
        second.contains("The components of this screen:\n- "),
        "{second}"
    );
    assert!(
        second.contains("\n- Choices: a form of questions"),
        "{second}"
    );
    assert_eq!(
        server.catalog_requests().len(),
        1,
        "no request for a description"
    );
}

#[tokio::test]
async fn an_inline_catalog_that_is_not_the_current_one_triggers_the_refetch() {
    let c = claimed();
    // The thread moved on: version 3 has one more component, and the message only carries the old
    // catalog inline (an agent that restarted holds none).
    let mut newer = document();
    newer["components"]["Note"] = json!({
        "type": "object", "description": "A note.",
        "properties": {"id": {"type": "string"}, "component": {"const": "Note"}, "text": {"type": "string"}},
        "required": ["id", "component", "text"], "additionalProperties": false});
    let newer_claim = Claimed {
        catalog_id: CATALOG_ID.into(),
        version: 3,
        digest: catalog_digest(&newer).unwrap(),
    };
    let server = endpoint_with_catalog(&newer, &newer_claim).await;
    let mut context = inline_context(&document(), &c);
    context.insert(CONTEXT_UI_REF.into(), reference(&newer_claim));
    context.insert(
        CONTEXT_THREAD_TOOLS.into(),
        json!({"url": server.url("t1"), "token": "tok", "expiresAt": future()}),
    );
    let ui = ui();
    let out = text_of(
        tool(&ui, "ui_catalog")
            .call(&ctx("ui_catalog", "c1", context), json!({}))
            .await,
    );
    let described: Value = serde_json::from_str(&out.content).unwrap();
    assert_eq!(described["version"], 3);
    let names: Vec<&str> = described["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Choices", "Column", "Note", "Text"]);
    assert_eq!(server.catalog_requests(), [None]);
}

#[tokio::test]
async fn an_expired_refused_or_missing_grant_and_a_dead_endpoint_degrade_to_text() {
    let c = claimed();
    let server = endpoint_with_catalog(&document(), &c).await;
    let ui = ui();
    let url = server.url("t1");
    let degraded = |out: &ToolOutput| assert!(out.is_error, "nothing is drawn without a catalog");
    for (what, context) in [
        (
            "expired",
            ref_context(&c, Some((&url, "tok", "2020-01-01T00:00:00Z"))),
        ),
        (
            "refused",
            ref_context(&c, Some((&url, "not-the-token", future()))),
        ),
        ("missing", ref_context(&c, None)),
        (
            "malformed",
            ref_context(&c, Some((&url, "tok", "tomorrow"))),
        ),
    ] {
        let out = shown(&ui, "c1", context).await;
        degraded(&out);
        assert!(!out.content.contains("not-the-token"), "{what}");
    }
    assert!(
        server.catalog_requests().is_empty(),
        "no call was made with a grant that cannot work"
    );
    // The endpoint goes away.
    drop(server);
    let out = shown(&ui, "c1", ref_context(&c, Some((&url, "tok", future())))).await;
    degraded(&out);
    assert!(ui.cache().is_empty(), "nothing was learned");
}

#[tokio::test]
async fn a_catalog_whose_digest_is_not_what_was_announced_is_never_used() {
    let c = claimed();
    // The endpoint claims the right digest for a document that is not that document.
    let mut tampered = document();
    tampered["components"]["Text"]["description"] = json!("Anything you like, including HTML.");
    let server = endpoint_with_catalog(&tampered, &c).await;
    let ui = ui();
    let out = shown(
        &ui,
        "c1",
        ref_context(&c, Some((&server.url("t1"), "tok", future()))),
    )
    .await;
    assert!(out.is_error);
    assert!(ui.cache().is_empty());
    // The same for an inline catalog that does not hash to its claim: it is not used, and the
    // current one is read again.
    let server = endpoint_with_catalog(&document(), &c).await;
    let mut context = inline_context(&tampered, &c);
    context.insert(
        CONTEXT_THREAD_TOOLS.into(),
        json!({"url": server.url("t1"), "token": "tok", "expiresAt": future()}),
    );
    let out = shown(&ui, "c1", context).await;
    assert!(
        !out.is_error,
        "read again from the endpoint: {}",
        out.content
    );
    assert_eq!(server.catalog_requests().len(), 1);
}

/// The endpoint gives a well-formed catalog of **another id** than the one this turn's renderer offers:
/// it is not used (the offer decides, not the endpoint), and nothing is kept.
#[tokio::test]
async fn a_catalog_that_was_read_again_must_be_one_the_renderer_offered() {
    let c = claimed();
    let mut other = document();
    other["catalogId"] = json!("https://example.test/another-catalog");
    let other_claimed = Claimed {
        catalog_id: "https://example.test/another-catalog".to_owned(),
        version: c.version,
        digest: catalog_digest(&other).unwrap(),
    };
    let server = endpoint_with_catalog(&other, &other_claimed).await;
    let ui = ui();
    let out = shown(
        &ui,
        "c1",
        ref_context(&c, Some((&server.url("t1"), "tok", future()))),
    )
    .await;
    assert_eq!(server.catalog_requests().len(), 1, "it was asked");
    assert!(
        out.is_error,
        "nothing is drawn with a catalog nobody offered"
    );
    assert!(ui.cache().is_empty());
}

#[tokio::test]
async fn a_process_that_has_the_digest_needs_neither_the_message_nor_the_endpoint() {
    let c = claimed();
    let ui = ui();
    // One message carried it inline ...
    assert!(
        !shown(&ui, "c1", inline_context(&document(), &c))
            .await
            .is_error
    );
    // ... a later one, handled by this process again, only names it, and there is no grant.
    assert!(!shown(&ui, "c2", ref_context(&c, None)).await.is_error);
}

// ---- show ----

/// One `show` call on a fresh context.
async fn run(
    show: &adam_llm_agent::DynTool,
    context: &Map<String, Value>,
    args: Value,
) -> ToolOutput {
    text_of(show.call(&ctx("show", "c1", context.clone()), args).await)
}

#[tokio::test]
async fn show_draws_blocks_in_a_column_under_a_title_and_emits_the_surface_as_an_artifact() {
    let ui = ui();
    let show = tool(&ui, "show");
    let context = inline_context(&document(), &claimed());
    let args = json!({
        "title": "Greeting",
        "blocks": [{"component": "Text", "text": "Hello"},
                   {"component": "Text", "text": "World", "variant": "caption"}]
    });
    let out = text_of(
        show.call(&ctx("show", "show-call-1", context.clone()), args.clone())
            .await,
    );
    assert!(!out.is_error);
    assert_eq!(out.content, "Shown to the person.");
    assert_eq!(out.artifacts.len(), 1);
    let artifact = &out.artifacts[0];
    assert_eq!(artifact.name, "ui");
    assert_eq!(artifact.mime_type.as_deref(), Some("application/a2ui+json"));
    let golden: Value = serde_json::from_str(include_str!("golden/show_blocks.json")).unwrap();
    assert_eq!(artifact.data, golden);
    // The same call again (a replay of the step) emits the very same surface.
    let again = text_of(show.call(&ctx("show", "show-call-1", context), args).await);
    assert_eq!(again.artifacts[0], *artifact);
}

#[tokio::test]
async fn one_block_and_no_title_is_the_root_itself() {
    let ui = ui();
    let out = text_of(
        tool(&ui, "show")
            .call(
                &ctx("show", "c1", inline_context(&document(), &claimed())),
                json!({"blocks": [{"component": "Text", "text": "Only"}]}),
            )
            .await,
    );
    let components = &out.artifacts[0].data[1]["updateComponents"]["components"];
    assert_eq!(
        components,
        &json!([{"id": "root", "component": "Text", "text": "Only"}])
    );
}

#[tokio::test]
async fn a_block_the_catalog_refuses_is_explained_to_the_model() {
    let ui = ui();
    let show = tool(&ui, "show");
    let context = inline_context(&document(), &claimed());

    let unknown = run(
        &show,
        &context,
        json!({"blocks": [{"component": "Cards", "cards": []}]}),
    )
    .await;
    assert!(unknown.is_error && unknown.artifacts.is_empty());
    assert!(
        unknown
            .content
            .contains("`Cards` is not a component of this screen")
            && unknown.content.contains("Choices, Column, Text"),
        "{}",
        unknown.content
    );
    let broken = run(
        &show,
        &context,
        json!({"blocks": [{"component": "Text", "text": "ok"}, {"component": "Text"}]}),
    )
    .await;
    assert!(
        broken.is_error && broken.content.starts_with("block 2 (Text):"),
        "{}",
        broken.content
    );
    let extra = run(
        &show,
        &context,
        json!({"blocks": [{"component": "Text", "text": "ok", "color": "red"}]}),
    )
    .await;
    assert!(
        extra.is_error && extra.content.contains("block 1 (Text)"),
        "{}",
        extra.content
    );
    let none = run(
        &show,
        &context,
        json!({"blocks": [{"text": "no component"}]}),
    )
    .await;
    assert!(
        none.content.contains("block 1 has no `component`"),
        "{}",
        none.content
    );
    let not_object = run(&show, &context, json!({"blocks": ["text"]})).await;
    assert!(not_object.content.contains("block 1 is not an object"));
    let empty = run(&show, &context, json!({"blocks": []})).await;
    assert!(empty.content.contains("needs 1 to 16"));
    let many: Vec<Value> = (0..17)
        .map(|_| json!({"component": "Text", "text": "x"}))
        .collect();
    assert!(
        run(&show, &context, json!({"blocks": many}))
            .await
            .content
            .contains("17 entries")
    );
    let bad_args = run(&show, &context, json!({"title": "x"})).await;
    assert!(bad_args.is_error && bad_args.content.contains("invalid arguments for `show`"));
}

#[tokio::test]
async fn show_and_ui_catalog_say_to_answer_in_text_when_there_is_no_catalog_to_read() {
    let ui = ui();
    for (what, context, expected) in [
        (
            "none",
            json!({CONTEXT_A2UI_RENDERER: {"catalogIds": [CATALOG_ID]}})
                .as_object()
                .cloned()
                .unwrap(),
            "this screen has no component catalog; answer in text",
        ),
        (
            "not offered",
            Map::new(),
            "this screen did not offer a component catalog this turn; answer in text",
        ),
        (
            "unreadable",
            ref_context(&claimed(), None),
            "the screen's components could not be read; answer in text",
        ),
    ] {
        let shown = text_of(
            tool(&ui, "show")
                .call(
                    &ctx("show", "c1", context.clone()),
                    json!({"blocks": [{"component": "Text", "text": "x"}]}),
                )
                .await,
        );
        assert!(
            shown.is_error && shown.content == expected,
            "{what}: {}",
            shown.content
        );
        assert!(shown.artifacts.is_empty());
        let listed = text_of(
            tool(&ui, "ui_catalog")
                .call(&ctx("ui_catalog", "c1", context), json!({}))
                .await,
        );
        assert!(
            listed.is_error && listed.content == expected,
            "{what}: {}",
            listed.content
        );
    }
}

// ---- ui_catalog ----

#[tokio::test]
async fn ui_catalog_gives_each_component_with_its_description_and_schema() {
    let ui = ui();
    let out = text_of(
        tool(&ui, "ui_catalog")
            .call(
                &ctx("ui_catalog", "c1", inline_context(&document(), &claimed())),
                json!({}),
            )
            .await,
    );
    assert!(!out.is_error);
    let described: Value = serde_json::from_str(&out.content).unwrap();
    assert_eq!(described["catalogId"], CATALOG_ID);
    assert_eq!(described["digest"], claimed().digest);
    let choices = &described["components"][0];
    assert_eq!(choices["name"], "Choices");
    assert_eq!(
        choices["schema"]["properties"]["component"]["const"],
        "Choices"
    );
    assert!(
        choices["description"]
            .as_str()
            .unwrap()
            .contains("up to 8 questions")
    );
}

#[test]
fn the_tool_set_and_the_card_entries_are_the_documented_ones() {
    let ui = ui();
    assert_eq!(
        ui.tools().names(),
        [
            "questions",
            "show",
            "ui_catalog",
            "plan_work",
            "plan_check",
            "plan_add"
        ]
    );
    let uris: Vec<String> = adam_ui::card_extensions()
        .into_iter()
        .map(|e| e.uri)
        .collect();
    assert_eq!(
        uris,
        [
            "https://a2ui.org/a2a-extension/a2ui/v1.0",
            "https://agents.vymalo.com/a2a/extensions/ui-catalog/v2",
            "https://agents.vymalo.com/a2a/extensions/thread-tools/v1",
            "https://agents.vymalo.com/a2a/extensions/mentions/v1",
            "https://agents.vymalo.com/a2a/extensions/questions/v1",
            "https://agents.vymalo.com/a2a/extensions/approvals/v1",
            "https://agents.vymalo.com/a2a/extensions/steer/v1",
        ]
    );
    let card = adam_ui::with_card_extensions(adam_a2a::AgentCardConfig::new(
        "a",
        "d",
        "http://localhost/".parse().unwrap(),
        "1",
    ));
    assert_eq!(card.extensions.len(), 7);
    assert!(format!("{ui:?}").contains("cached_catalogs"));
}
