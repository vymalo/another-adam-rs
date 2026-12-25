//! `show { blocks, title? }` and `ui_catalog {}`: draw components on the person's screen, and read
//! which components there are.
//!
//! One `show` tool, not one tool per component: the set of components is the screen's and changes
//! with its version, the tool list of a model should not, and a screen is several blocks together.
//! The model reads the components with `ui_catalog` (their names, what they are for, and the JSON
//! Schema of each), then calls `show` with blocks `{component, ...properties}`; each is checked
//! against the catalog's schema, and what is wrong comes back to the model in words. A good call is
//! emitted as a run artifact `ui` of media type `application/a2ui+json` (the A2UI messages), which
//! the A2A server sends as a data part; the result the model reads is "Shown to the person.".

use adam_llm_agent::ToolAccess;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use adam_a2a::A2UI_MEDIA_TYPE;
use adam_llm_agent::{
    Artifact, Preview, StepStyle, Tool, ToolCtx, ToolError, ToolOutput, parse_args,
};
use adam_model::ToolSpec;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::catalog::Catalog;
use crate::resolve::{Resolved, UiState};
use crate::show_preview::ShowPreview;
use crate::surface::{safe_id, surface};

/// The name of the tool that draws.
pub const SHOW: &str = "show";

/// The name of the tool that lists the components.
pub const UI_CATALOG: &str = "ui_catalog";

/// The most blocks one `show` may draw.
pub const MAX_BLOCKS: usize = 16;

/// The most components one `show` may make, the blocks inside others included.
pub(crate) const MAX_COMPONENTS: usize = 100;

/// The deepest a block may sit inside others. A screen reads eight levels, the root's among them.
const MAX_DEPTH: usize = 5;

/// The component that asks the person questions. `show` refuses it: see [`CHOICES`] in the docs of
/// [`Show`].
pub(crate) const CHOICES: &str = "Choices";

/// The most bytes of the list of components in `show`'s description: a screen with sixty-four
/// components would put a page of text in front of the model at every turn.
const MAX_LIST_BYTES: usize = 2 * 1024;

/// The most characters of what a component is for, in that list: its first sentence, cut.
const MAX_ABOUT_CHARS: usize = 100;

/// The longest a message about a block may be, for the model.
const MAX_PROBLEM_BYTES: usize = 2 * 1024;

#[derive(Debug, Deserialize)]
struct Args {
    blocks: Vec<Value>,
    title: Option<String>,
}

/// Why there is nothing to draw with, as the text the model reads.
fn unavailable(resolved: Resolved) -> Result<Arc<Catalog>, ToolOutput> {
    match resolved {
        Resolved::Found(catalog) => Ok(catalog),
        Resolved::NotOffered => Err(ToolOutput::error(
            "this screen did not offer a component catalog this turn; answer in text",
        )),
        Resolved::NoCatalog => Err(ToolOutput::error(
            "this screen has no component catalog; answer in text",
        )),
        Resolved::Unreadable(reason) => {
            tracing::debug!(%reason, "the screen's components could not be read; the answer is in text");
            Err(ToolOutput::error(
                "the screen's components could not be read; answer in text",
            ))
        }
    }
}

fn cut(mut text: String) -> String {
    if text.len() > MAX_PROBLEM_BYTES {
        let mut end = MAX_PROBLEM_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(" ...");
    }
    text
}

/// What the root of a `show` is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Root {
    /// The only block, when there is one and no title; a `Column` otherwise.
    Fitting,
    /// Always a `Column`: a drawing that grows gets its second block under the same root.
    Column,
}

/// The components of a `show`: the blocks as `b1`..`bn`, laid out in a `Column` (under a `Text` that
/// is the title, when there is one), the `Column` being the root. A single block with no title is the
/// root itself, so a screen with no `Column` can still show one component.
///
/// A block that holds others (`Tabs`, `Accordion`, `Stack`) names them by id on the wire. A model
/// writes them where they belong instead: a `child` or an entry of `children` may be the block itself,
/// and a `child` may be a list of blocks. Each is taken out here, as `b2-1`, and its id left in its
/// place. A model that keeps the wire's way gives a block an `id` and names it: such a block is drawn
/// where it is named, and not a second time in the `Column`.
///
/// # Errors
///
/// What is wrong with the call, for the model.
pub(crate) fn components(
    catalog: &Catalog,
    blocks: &[Value],
    title: Option<&str>,
    root: Root,
) -> Result<Vec<Value>, String> {
    if blocks.is_empty() || blocks.len() > MAX_BLOCKS {
        return Err(format!(
            "`blocks` has {} entries; it needs 1 to {MAX_BLOCKS}",
            blocks.len()
        ));
    }
    let mut layout = Layout::new(catalog, blocks)?;
    let title = title.map(str::trim).filter(|t| !t.is_empty());
    if let Some(title) = title {
        let text = json!({"id": "title", "component": "Text", "text": title, "variant": "h3"});
        catalog
            .validate(&text)
            .map_err(|problem| format!("the title cannot be shown: {problem}"))?;
        layout.made.push(text);
    }
    for (n, block) in blocks.iter().enumerate() {
        let n = n + 1;
        layout.place(block, format!("b{n}"), &n.to_string(), 0)?;
    }
    let top: Vec<String> = title
        .map(|_| "title".to_owned())
        .into_iter()
        .chain((1..=blocks.len()).map(|n| format!("b{n}")))
        .filter(|id| !layout.named.contains(id))
        .collect();
    let mut made = layout.made;
    match top.as_slice() {
        [] => {
            return Err(
                "every block is inside another one: leave at least one block that no other names"
                    .into(),
            );
        }
        [only] if root == Root::Fitting => {
            // One block and no title: it is the root.
            for component in &mut made {
                if component["id"] == Value::String(only.clone()) {
                    component["id"] = Value::String("root".into());
                }
            }
        }
        _ => {
            let column = json!({"id": "root", "component": "Column", "children": top});
            catalog.validate(&column).map_err(|problem| {
                format!("this screen cannot lay several blocks out together ({problem}); show one block at a time")
            })?;
            made.insert(0, column);
        }
    }
    all_drawn(&made)?;
    Ok(made)
}

/// Whether every component hangs from the root: two blocks that name each other hang from nothing.
fn all_drawn(made: &[Value]) -> Result<(), String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut next = vec!["root"];
    while let Some(id) = next.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(component) = made.iter().find(|c| c["id"] == *id) {
            next.extend(held(component).into_iter().filter_map(Value::as_str));
        }
    }
    if seen.len() == made.len() {
        Ok(())
    } else {
        Err("some blocks name each other as children, so none of them would be drawn".into())
    }
}

/// The values of `component` that stand for another one: its `child`, its `children`, and the
/// `child` of each entry of its lists (a tab, a section). The rows of a table are the agent's data.
fn held(component: &Value) -> Vec<&Value> {
    let Some(props) = component.as_object() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (key, value) in props {
        match (key.as_str(), value) {
            ("child", child) => found.push(child),
            ("children", Value::Array(children)) => found.extend(children),
            ("rows", _) => {}
            (_, Value::Array(entries)) => {
                found.extend(entries.iter().filter_map(|entry| entry.get("child")));
            }
            _ => {}
        }
    }
    found
}

/// The blocks of one `show` as they are taken out of each other.
struct Layout<'a> {
    catalog: &'a Catalog,
    /// The ids the model gave its blocks, and the ones they are drawn under.
    ids: HashMap<&'a str, String>,
    /// The blocks another one holds by name.
    named: HashSet<String>,
    made: Vec<Value>,
}

impl<'a> Layout<'a> {
    fn new(catalog: &'a Catalog, blocks: &'a [Value]) -> Result<Self, String> {
        let mut ids = HashMap::new();
        for (n, block) in blocks.iter().enumerate() {
            let n = n + 1;
            if let Some(id) = block.get("id").and_then(Value::as_str)
                && ids.insert(id, format!("b{n}")).is_some()
            {
                return Err(format!("block {n} has the id of another block, `{id}`"));
            }
        }
        Ok(Self {
            catalog,
            ids,
            named: HashSet::new(),
            made: Vec::with_capacity(blocks.len() + 2),
        })
    }

    /// Takes `block` in under `id`, and every block written inside it. `at` is its place for the
    /// model: `2` for the second block, `2.1` for the first one in it.
    fn place(&mut self, block: &Value, id: String, at: &str, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err(format!(
                "block {at} is nested too deep (at most {MAX_DEPTH})"
            ));
        }
        if self.made.len() >= MAX_COMPONENTS {
            return Err(format!(
                "there are too many blocks, the nested ones included; at most {MAX_COMPONENTS}"
            ));
        }
        let Value::Object(props) = block else {
            return Err(format!(
                "block {at} is not an object {{\"component\": ..., ...}}"
            ));
        };
        let Some(component) = props.get("component").and_then(Value::as_str) else {
            return Err(format!(
                "block {at} has no `component`; the components are: {}",
                self.catalog.names()
            ));
        };
        if component == CHOICES {
            return Err(format!(
                "block {at} is a `{CHOICES}` form, which `show` cannot draw: nobody could answer it, so it \
                 would be a dead form. To ask the person something, call `questions`: the set is drawn a step at a time and the answers come back as the result"
            ));
        }
        let what = format!("block {at} ({component})");
        let mut instance = props.clone();
        // Its place among the components is before what it holds: the root's children read in order.
        let slot = self.made.len();
        self.made.push(Value::Null);
        let mut inner = 0;
        for (key, value) in &mut instance {
            match (key.as_str(), value) {
                ("child", child) => self.hold(child, &id, at, &what, &mut inner, depth)?,
                ("children", Value::Array(children)) => {
                    for child in children {
                        self.hold(child, &id, at, &what, &mut inner, depth)?;
                    }
                }
                ("rows", _) => {}
                (_, Value::Array(entries)) => {
                    for entry in entries {
                        if let Some(child) = entry.get_mut("child") {
                            self.hold(child, &id, at, &what, &mut inner, depth)?;
                        }
                    }
                }
                _ => {}
            }
        }
        instance.insert("id".into(), Value::String(id));
        let instance = Value::Object(instance);
        self.catalog
            .validate(&instance)
            .map_err(|problem| format!("{what}: {problem}"))?;
        self.made[slot] = instance;
        Ok(())
    }

    /// Leaves the id of a block where the block was written, or the id it is drawn under where the
    /// model wrote the one it gave. Anything else stays for the schema to refuse.
    fn hold(
        &mut self,
        child: &mut Value,
        id: &str,
        at: &str,
        what: &str,
        inner: &mut usize,
        depth: usize,
    ) -> Result<(), String> {
        let block = match child {
            Value::String(name) => {
                let Some(drawn) = self.ids.get(name.as_str()) else {
                    return Err(format!(
                        "{what}: no block of this call has the id `{name}`; write the block itself as the child: {{\"component\": ..., ...}}"
                    ));
                };
                if !self.named.insert(drawn.clone()) {
                    return Err(format!("{what}: `{name}` is already inside another block"));
                }
                *child = Value::String(drawn.clone());
                return Ok(());
            }
            Value::Array(blocks) => json!({"component": "Column", "children": blocks}),
            Value::Object(_) => child.clone(),
            _ => return Ok(()),
        };
        *inner += 1;
        let inside = format!("{id}-{inner}");
        self.place(&block, inside.clone(), &format!("{at}.{inner}"), depth + 1)?;
        *child = Value::String(inside);
        Ok(())
    }
}

/// What `show` is, before the screen says which components it has: when to use it and when not,
/// what the person sees, the limits and one example.
fn base_description() -> String {
    format!(
        "Show the person something on their screen, beside your text answer: at most {MAX_BLOCKS} \
         blocks, each a component, in a column. Use it when the answer has a shape, and say less in text. Finds or options are cards, in tabs when of several kinds; a \
         comparison is a table; figures are stats or a chart; how something works is a diagram or an \
         interactive drawing, when the screen has one; a plan is a checklist or a timeline; what most skip is folded. A short answer stays in your text. A component that holds others \
         takes the blocks themselves: {{\"label\": \"Hotels\", \"child\": {{\"component\": \"Cards\", \
         ...}}}}; `child` may be a list. Never use it to ask the person something: a `{CHOICES}` \
         form is refused, use `questions`. An `Image` names a shared file by its sha256. Call \
         `ui_catalog` first; a block that breaks a schema is refused with the reason. You still \
         answer in text. Example: {{\"blocks\": [{{\"component\": \"Callout\", \"tone\": \
         \"warning\", \"title\": \"Two tests fail\", \"text\": \"Both are in the parser.\"}}]}}"
    )
}

/// The description of `show` for a conversation whose screen has `catalog`: what it is, then each
/// component with the first sentence of what it is for, so that a block names a component that
/// exists on the first call (`ui_catalog` still gives the properties of each).
pub(crate) fn describe_show(catalog: &Catalog) -> String {
    let mut list = String::new();
    let mut left_out = 0usize;
    for component in catalog.components() {
        let about = if component.name() == CHOICES {
            // The catalog may say what the form is for; here only what `show` does with it.
            "a form of questions: not for `show`, ask with `questions`".to_owned()
        } else {
            first_sentence(component.description())
        };
        let line = if about.is_empty() {
            format!("\n- {}", component.name())
        } else {
            format!("\n- {}: {about}", component.name())
        };
        if list.len() + line.len() > MAX_LIST_BYTES {
            left_out += 1;
        } else {
            list.push_str(&line);
        }
    }
    let more = if left_out > 0 {
        format!("\n- and {left_out} more: see `ui_catalog`")
    } else {
        String::new()
    };
    format!(
        "{} The components of this screen:{list}{more}",
        base_description()
    )
}

/// The first sentence of `text` (up to the first full stop followed by a space, or the first line
/// break), cut to [`MAX_ABOUT_CHARS`] characters.
fn first_sentence(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    let end = line.find(". ").map_or(line.len(), |at| at + 1);
    let sentence = line[..end].trim();
    if sentence.chars().count() <= MAX_ABOUT_CHARS {
        return sentence.to_owned();
    }
    let mut cut: String = sentence.chars().take(MAX_ABOUT_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// `show`. Made by [`Ui::tools`](crate::Ui::tools).
///
/// It draws what is to be **looked at**. A `Choices` block is refused: a form drawn by `show` is
/// not a question the conversation waits on, so it accepts no answer (the screen enables a form only
/// while the conversation is blocked on one), and the person would see a form that is dead. The
/// refusal tells the model to ask with [`Questions`](crate::Questions).
///
/// Its description is the one this crate makes ([`ThreadTools`](crate::ThreadTools) rewrites it each
/// turn, from the conversation's catalog, to list the screen's components); in a composition that
/// has no such source it tells the model to call `ui_catalog`.
#[derive(Clone)]
pub struct Show {
    state: Arc<UiState>,
}

impl std::fmt::Debug for Show {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Show").finish_non_exhaustive()
    }
}

impl Show {
    pub(crate) fn new(state: Arc<UiState>) -> Self {
        Self { state }
    }
}

/// The surface the call `call_id` draws, early and in the end.
fn surface_of(call_id: &str) -> String {
    format!("show-{}", safe_id(call_id))
}

#[async_trait]
impl Tool for Show {
    /// Draws the blocks while the model writes them, with a catalog this process already holds.
    fn preview(&self, call_id: &str, context: &serde_json::Map<String, Value>) -> Option<Preview> {
        let catalog = self.state.current_if_held(context)?;
        Some(Preview::new(ShowPreview::new(catalog, surface_of(call_id))))
    }

    /// Draws on the person's screen: two `show` calls keep the model's order (ADR 0049).
    fn access(&self, _args: &serde_json::Value) -> ToolAccess {
        ToolAccess::writes("screen")
    }

    /// The step of a call is called "Show on your screen".
    fn step_style(&self) -> StepStyle {
        StepStyle::default().with_label("Show on your screen")
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SHOW.to_owned(),
            description: base_description(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "blocks": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": MAX_BLOCKS,
                        "description": "The blocks, top to bottom",
                        "items": {
                            "type": "object",
                            "properties": {"component": {"type": "string", "description": "A component name from `ui_catalog`"}},
                            "required": ["component"],
                            "additionalProperties": true
                        }
                    },
                    "title": {"type": "string", "description": "A heading drawn above the blocks. Write it before `blocks`: the person sees the call as you write it"}
                },
                "required": ["blocks"]
            }),
        }
    }

    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let args: Args = match parse_args(SHOW, args) {
            Ok(args) => args,
            Err(refusal) => return Ok(refusal),
        };
        let catalog = match unavailable(self.state.resolve(ctx.context_map()).await) {
            Ok(catalog) => catalog,
            Err(output) => return Ok(output),
        };
        let components =
            match components(&catalog, &args.blocks, args.title.as_deref(), Root::Fitting) {
                Ok(components) => components,
                Err(problem) => return Ok(ToolOutput::error(cut(problem))),
            };
        let id = surface_of(ctx.call_id());
        let messages = surface(&id, catalog.catalog_id(), components);
        Ok(
            ToolOutput::text("Shown to the person.").with_artifact(Artifact::new(
                "ui",
                Some(A2UI_MEDIA_TYPE.to_owned()),
                messages,
            )),
        )
    }
}

/// `ui_catalog`. Made by [`Ui::tools`](crate::Ui::tools).
#[derive(Clone)]
pub struct UiCatalogTool {
    state: Arc<UiState>,
}

impl std::fmt::Debug for UiCatalogTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiCatalogTool").finish_non_exhaustive()
    }
}

impl UiCatalogTool {
    pub(crate) fn new(state: Arc<UiState>) -> Self {
        Self { state }
    }
}

#[async_trait]
impl Tool for UiCatalogTool {
    /// Reads the screen's catalog and changes nothing.
    fn access(&self, _args: &serde_json::Value) -> ToolAccess {
        ToolAccess::Independent
    }

    /// The step of a call is called "List what the screen can draw".
    fn step_style(&self) -> StepStyle {
        StepStyle::default().with_label("List what the screen can draw")
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: UI_CATALOG.to_owned(),
            description: "List the components the person's screen can draw: for each its name, what it \
                is for and the JSON Schema of its properties. Call it before `show`. The list is the \
                screen's, so it can differ from one conversation to the next."
                .to_owned(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        Ok(
            match unavailable(self.state.resolve(ctx.context_map()).await) {
                Ok(catalog) => ToolOutput::text(catalog.describe().to_string()),
                Err(output) => output,
            },
        )
    }
}
