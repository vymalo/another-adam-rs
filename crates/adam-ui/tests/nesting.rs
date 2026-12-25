//! Blocks inside blocks: a model writes a tab's cards where they belong, and `show` takes them apart
//! into the flat list of components a surface is, so that every one is drawn once. The catalog is
//! version 9, the one with `Tabs`, `Accordion` and `Stack`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_a2a_runtime::{CONTEXT_A2UI_RENDERER, CONTEXT_UI_CATALOG, CONTEXT_UI_REF};
use adam_llm_agent::{ToolCtx, ToolOutput};
use adam_mcp::McpPolicy;
use adam_runtime::NoopSink;
use adam_ui::{Ui, catalog_digest};
use serde_json::{Map, Value, json};

const CATALOG_ID: &str = "https://agents.vymalo.com/a2ui/catalogs/chat";

fn context() -> Map<String, Value> {
    let mut document: Value =
        serde_json::from_str(include_str!("fixtures/catalog-v9.json")).unwrap();
    document["protocolVersion"] = json!("1.0");
    let digest = catalog_digest(&document).unwrap();
    json!({
        CONTEXT_UI_REF: {"catalogId": CATALOG_ID, "version": 9, "digest": digest},
        CONTEXT_A2UI_RENDERER: {"catalogIds": [CATALOG_ID]},
        CONTEXT_UI_CATALOG: {
            "catalogId": CATALOG_ID, "version": 9, "digest": digest, "catalog": document},
    })
    .as_object()
    .cloned()
    .unwrap()
}

async fn show(args: Value) -> ToolOutput {
    let ui = Ui::new(McpPolicy::default());
    let tool = ui.tools().get("show").cloned().unwrap();
    let ctx = ToolCtx::detached("show", "c1", Arc::new(NoopSink)).with_context(context());
    match tool.call(&ctx, args).await {
        Ok(out) => out,
        Err(problem) => panic!("show: {problem}"),
    }
}

/// The components of the surface, by id.
fn components(out: &ToolOutput) -> Vec<Value> {
    assert!(!out.is_error, "{}", out.content);
    out.artifacts[0].data[1]["updateComponents"]["components"]
        .as_array()
        .unwrap()
        .clone()
}

fn at<'a>(components: &'a [Value], id: &str) -> &'a Value {
    let found: Vec<_> = components.iter().filter(|c| c["id"] == id).collect();
    assert_eq!(found.len(), 1, "`{id}` in {components:#?}");
    found[0]
}

fn text(words: &str) -> Value {
    json!({"component": "Text", "text": words})
}

async fn refusal(blocks: Value) -> String {
    let out = show(json!({"blocks": blocks})).await;
    assert!(out.is_error, "{}", out.content);
    assert!(out.artifacts.is_empty());
    out.content
}

#[tokio::test]
async fn a_tab_holds_the_block_written_in_it() {
    let out = show(json!({"title": "A weekend in Kribi", "blocks": [
        text("Two places fit."),
        {"component": "Tabs", "tabs": [
            {"label": "Hotels", "child": {"component": "Cards", "cards": [{"title": "Hotel Ilomba"}]}},
            {"label": "Food", "child": text("Fish, by the harbour.")}]}
    ]}))
    .await;
    let made = components(&out);
    assert_eq!(at(&made, "root")["children"], json!(["title", "b1", "b2"]));
    assert_eq!(
        at(&made, "b2")["tabs"],
        json!([{"label": "Hotels", "child": "b2-1"}, {"label": "Food", "child": "b2-2"}])
    );
    assert_eq!(at(&made, "b2-1")["component"], "Cards");
    assert_eq!(at(&made, "b2-2")["text"], "Fish, by the harbour.");
    assert_eq!(made.len(), 6);
}

#[tokio::test]
async fn a_child_that_is_a_list_of_blocks_is_a_column_of_them() {
    let out = show(json!({"blocks": [{"component": "Accordion", "items": [
        {"title": "How it was counted", "child": [text("By hand."), text("Twice.")]}]}]}))
    .await;
    let made = components(&out);
    // The only block is the root, and what it holds hangs from it.
    assert_eq!(at(&made, "root")["component"], "Accordion");
    assert_eq!(at(&made, "root")["items"][0]["child"], "b1-1");
    assert_eq!(at(&made, "b1-1")["component"], "Column");
    assert_eq!(at(&made, "b1-1")["children"], json!(["b1-1-1", "b1-1-2"]));
    assert_eq!(at(&made, "b1-1-2")["text"], "Twice.");
}

#[tokio::test]
async fn a_block_named_by_its_id_is_drawn_where_it_is_named_and_not_twice() {
    let out = show(json!({"blocks": [
        {"id": "row", "component": "Stack", "children": ["left", "right"]},
        {"id": "left", "component": "Text", "text": "Left"},
        {"id": "right", "component": "Text", "text": "Right"},
        text("Under both.")
    ]}))
    .await;
    let made = components(&out);
    assert_eq!(at(&made, "root")["children"], json!(["b1", "b4"]));
    assert_eq!(at(&made, "b1")["children"], json!(["b2", "b3"]));
}

#[tokio::test]
async fn the_rows_of_a_table_are_data_whatever_they_are_called() {
    let out = show(json!({"blocks": [{"component": "Table",
        "columns": [{"key": "child", "label": "Child"}, {"key": "age", "label": "Age"}],
        "rows": [{"child": "Awa", "age": 7}]}]}))
    .await;
    assert_eq!(at(&components(&out), "root")["rows"][0]["child"], "Awa");
}

#[tokio::test]
async fn what_cannot_be_drawn_is_explained_with_its_place() {
    let named = refusal(json!([
        {"component": "Tabs", "tabs": [{"label": "One", "child": "nowhere"}]}]))
    .await;
    assert!(
        named.contains("block 1 (Tabs): no block of this call has the id `nowhere`"),
        "{named}"
    );

    let shared = refusal(json!([
        {"component": "Stack", "children": ["a", "a"]},
        {"id": "a", "component": "Text", "text": "A"}]))
    .await;
    assert!(
        shared.contains("`a` is already inside another block"),
        "{shared}"
    );

    let twins = refusal(json!([
        {"id": "a", "component": "Text", "text": "A"},
        {"id": "a", "component": "Text", "text": "B"}]))
    .await;
    assert!(
        twins.contains("block 2 has the id of another block, `a`"),
        "{twins}"
    );

    let inner = refusal(json!([
        text("One"),
        {"component": "Stack", "children": [text("Fine"), {"component": "Text"}]}]))
    .await;
    assert!(inner.contains("block 2.2 (Text): "), "{inner}");

    let form = refusal(json!([
        {"component": "Stack", "children": [{"component": "Choices", "questions": []}]}]))
    .await;
    assert!(form.contains("block 1.1 is a `Choices` form"), "{form}");
}

#[tokio::test]
async fn blocks_that_hold_each_other_are_refused() {
    let all = refusal(json!([
        {"id": "a", "component": "Stack", "children": ["b"]},
        {"id": "b", "component": "Stack", "children": ["a"]}]))
    .await;
    assert!(all.contains("every block is inside another one"), "{all}");

    let some = refusal(json!([
        text("Drawn"),
        {"id": "a", "component": "Stack", "children": ["b"]},
        {"id": "b", "component": "Stack", "children": ["a"]}]))
    .await;
    assert!(some.contains("name each other as children"), "{some}");
}

#[tokio::test]
async fn the_depth_and_the_number_of_blocks_are_bounded() {
    let mut deep = text("The bottom");
    for _ in 0..5 {
        deep = json!({"component": "Stack", "children": [deep]});
    }
    assert!(
        !show(json!({"blocks": [deep.clone()]})).await.is_error,
        "five levels are drawn"
    );
    let deeper = refusal(json!([{"component": "Stack", "children": [deep]}])).await;
    assert!(deeper.contains("nested too deep (at most 5)"), "{deeper}");

    let fifty: Vec<Value> = (0..50).map(|n| text(&format!("Line {n}"))).collect();
    let many = refusal(json!([
        {"component": "Stack", "children": fifty.clone()},
        {"component": "Stack", "children": fifty}]))
    .await;
    assert!(many.contains("too many blocks"), "{many}");
}
