//! The searchable group `mine`: the tools of the servers attached to the conversation, behind one
//! loader (ADR 0066, decisions 2, 3 and 7, slice S2).
//!
//! A conversation's attached servers are another system's: the orchestration layer relays them
//! through the thread-tools endpoint, and a person can attach or detach one between two messages.
//! An agent that starts lean (`tools_loading: lazy`, the default, or `searchable`) does not get
//! their tools in its first request. It gets **one loader**, `load__group__mine`, whose schema
//! and description are constants, so the tools array does not move with what a thread attached.
//! The loader searches the attached tools by words (`query`), pages them (`offset`, `limit`), lists
//! a page without loading it (`list_only`) or loads it: the tools it loads are offered from the
//! next call, and the run records their **names** in its loaded set, never the query, so a replay
//! builds the same request whatever the endpoint lists later (decision 5).
//!
//! A tool the source marks **eager** ([`Listing::eager`]) stays in every request: the contract's
//! own tools (`turn_output`, `ask_agent`, ...) and a tool whose server the deployment attaches to
//! this agent's new threads by default, as the endpoint says per tool. Lazy never widens access:
//! the group holds only what the source lists for this conversation, and a call to a member the
//! run did not load is refused with what to do.
//!
//! ```mermaid
//! sequenceDiagram
//!     participant L as LlmAgent (model step)
//!     participant G as AttachedGroup
//!     participant S as the source (thread tools)
//!     L->>G: listing(ctx)
//!     G->>S: listing(ctx)
//!     S-->>G: tools, notes, eager names
//!     G-->>L: eager tools, loaded members, and load__group__mine when a member exists
//!     L->>G: call(load__group__mine, {query, offset, limit, list_only})
//!     G->>S: listing(ctx)
//!     G-->>L: the page, and the names it loaded (or nothing loaded, with list_only)
//!     L->>G: call(member)
//!     G->>S: call(member), when the run loaded it
//! ```
//!
//! ```mermaid
//! stateDiagram-v2
//!     [*] --> Offered: the source lists it as eager
//!     [*] --> Held: the source lists it, not eager
//!     Held --> Loaded: a load names it
//!     Held --> Held: a call is refused (not loaded)
//!     Loaded --> Loaded: the source does not list it this turn (not offered, not removed)
//!     Offered --> [*]: the server is detached
//!     Loaded --> [*]: the server is detached (a call fails at the endpoint)
//! ```

use std::sync::Arc;

use adam_llm_agent::{
    Declared, DynToolSource, Listing, Loaded, Loader, SourceCtx, ToolAccess, ToolCtx, ToolError,
    ToolOutput, ToolSource, Withheld,
};
use adam_model::ToolSpec;
use async_trait::async_trait;
use serde_json::{Value, json};

/// The name of the group of the conversation's attached tools.
pub const ATTACHED_GROUP: &str = "mine";

/// The loader of [`ATTACHED_GROUP`]: `load__group__mine`.
pub const ATTACHED_LOADER: &str = "load__group__mine";

/// How many tools one page holds when the call names no `limit`.
pub const ATTACHED_PAGE: usize = 10;

/// The most tools one page may hold.
pub const ATTACHED_MAX_PAGE: usize = 25;

/// The longest `query`, in characters: more is refused.
const MAX_QUERY_CHARS: usize = 200;

/// The most characters of a tool's description a listed page shows.
const LISTED_DESCRIPTION_CHARS: usize = 160;

/// What the group is for, as the recap of a compaction keeps it.
const NOTE: &str = "the tools of the servers attached to this conversation";

/// The tools of an inner [`ToolSource`] (the thread tools) behind the searchable loader
/// `load__group__mine`, for an agent that starts lean (adam-rs ADR 0066, S2).
///
/// `own` are the agent's own tool names: a listed tool of the same name is the agent's (its own
/// tool wins the name clash), so the group never holds it nor refuses a call to it.
pub struct AttachedGroup {
    inner: DynToolSource,
    own: Arc<[String]>,
}

impl std::fmt::Debug for AttachedGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachedGroup")
            .field("own", &self.own.len())
            .finish_non_exhaustive()
    }
}

/// One turn's view of the inner source: what it offers in every request, and the group's members.
struct Split {
    listing: Listing,
    /// The members, by name, in the listing's order.
    members: Vec<ToolSpec>,
}

impl Split {
    fn member(&self, name: &str) -> Option<&ToolSpec> {
        self.members.iter().find(|spec| spec.name == name)
    }
}

impl AttachedGroup {
    /// The group over `inner`, for an agent whose own tools are `own`.
    pub fn new(inner: DynToolSource, own: impl Into<Arc<[String]>>) -> Self {
        Self {
            inner,
            own: own.into(),
        }
    }

    /// The inner source's listing, and which of its tools are members: every listed tool that is
    /// not eager, not the agent's own and not the loader's name.
    async fn split(&self, ctx: &SourceCtx) -> Split {
        let listing = self.inner.listing(ctx).await;
        let members = listing
            .specs
            .iter()
            .filter(|spec| {
                !listing.is_eager(&spec.name)
                    && !self.own.contains(&spec.name)
                    && spec.name != ATTACHED_LOADER
            })
            .cloned()
            .collect();
        Split { listing, members }
    }
}

/// The names the run has loaded through `load__group__mine`, in the order it loaded them.
fn loaded_names(loaded: &[Loaded]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for one in loaded.iter().filter(|one| one.loader == ATTACHED_LOADER) {
        for tool in &one.tools {
            if !out.contains(tool) {
                out.push(tool.clone());
            }
        }
    }
    out
}

/// The loader's tool: constant bytes, whatever the conversation attached.
fn loader_spec() -> ToolSpec {
    ToolSpec {
        name: ATTACHED_LOADER.to_owned(),
        description: "Get more tools: find and load the tools of the servers attached to this \
                      conversation (the person's own and the deployment's). It finds tools only: it \
                      does not search the web and answers no question. A tool you already have needs \
                      no load: call it. Give `query` words for what the tool does, never the \
                      person's topic; without it, every tool is listed. A call loads the page it \
                      finds, and the tools are available from your next call, added after the ones \
                      you have; `list_only: true` only lists the page. Load only what the task \
                      needs: each load costs one full re-read of the prompt."
            .to_owned(),
        parameters: json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "What the tool does or the app it is for, such as `calendar`: looked for in a tool's name and description. Empty or absent: every tool."
                },
                "offset": {
                    "type": "integer",
                    "minimum": 0,
                    "description": "How many matching tools to skip (default 0)."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": ATTACHED_MAX_PAGE,
                    "description": "How many matching tools one page holds (default 10)."
                },
                "list_only": {
                    "type": "boolean",
                    "description": "true: list the page and load nothing."
                }
            },
            "additionalProperties": false
        }),
    }
}

/// A call's arguments, checked.
#[derive(Debug, PartialEq, Eq)]
struct Ask {
    words: Vec<String>,
    offset: usize,
    limit: usize,
    list_only: bool,
}

/// `args` as an [`Ask`], or what is wrong with them, for the model to read.
fn ask_of(args: &Value) -> Result<Ask, String> {
    let empty = serde_json::Map::new();
    let map = match args {
        Value::Object(map) => map,
        Value::Null => &empty,
        _ => return Err("the arguments are a JSON object".to_owned()),
    };
    if let Some(key) = map
        .keys()
        .find(|key| !matches!(key.as_str(), "query" | "offset" | "limit" | "list_only"))
    {
        return Err(format!(
            "`{key}` is not an argument: use `query`, `offset`, `limit` and `list_only`"
        ));
    }
    let query = match map.get("query") {
        None | Some(Value::Null) => "",
        Some(Value::String(text)) => text.as_str(),
        Some(_) => return Err("`query` is a string".to_owned()),
    };
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(format!("`query` is at most {MAX_QUERY_CHARS} characters"));
    }
    let number = |key: &str, default: usize| -> Result<usize, String> {
        match map.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(value) => value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| format!("`{key}` is a whole number, 0 or more")),
        }
    };
    let offset = number("offset", 0)?;
    let limit = number("limit", ATTACHED_PAGE)?;
    if !(1..=ATTACHED_MAX_PAGE).contains(&limit) {
        return Err(format!("`limit` is 1 to {ATTACHED_MAX_PAGE}"));
    }
    let list_only = match map.get("list_only") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("`list_only` is true or false".to_owned()),
    };
    let words = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    Ok(Ask {
        words,
        offset,
        limit,
        list_only,
    })
}

/// The members that match `words`, best first: the more words a tool's name and description hold,
/// the higher; then by name. No words: every member, by name.
fn matches<'a>(members: &'a [ToolSpec], words: &[String]) -> Vec<&'a ToolSpec> {
    let mut scored: Vec<(usize, &ToolSpec)> = members
        .iter()
        .map(|spec| {
            let text =
                format!("{} {}", spec.name.replace('_', " "), spec.description).to_lowercase();
            let score = words
                .iter()
                .filter(|word| text.contains(word.as_str()))
                .count();
            (score, spec)
        })
        .filter(|(score, _)| words.is_empty() || *score > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().map(|(_, spec)| spec).collect()
}

/// The attached tools every request has already (eager ones, `<server>__<tool>`), those that match `words` alone when one
/// does. The contract's own tools (`turn_output`) are not named: nobody looks for them here.
fn offered<'a>(listing: &'a Listing, words: &[String]) -> Vec<&'a str> {
    let eager: Vec<ToolSpec> = listing
        .specs
        .iter()
        .filter(|spec| listing.is_eager(&spec.name) && spec.name.contains("__"))
        .cloned()
        .collect();
    let hits: Vec<String> = matches(&eager, words)
        .into_iter()
        .map(|spec| spec.name.clone())
        .collect();
    listing
        .specs
        .iter()
        .map(|spec| spec.name.as_str())
        .filter(|name| {
            if hits.is_empty() {
                eager.iter().any(|spec| spec.name == *name)
            } else {
                hits.iter().any(|hit| hit == name)
            }
        })
        .collect()
}

/// What a search that found nothing tells the model. A small model calls the loader with the person's topic, as if it searched
/// the web; the answer says what the loader is, names what it can call now, and says what to do when no tool fits.
fn nothing_found(listing: &Listing, words: &[String], members: usize) -> String {
    let have = offered(listing, words);
    let have = if have.is_empty() {
        String::new()
    } else {
        format!(
            " You already have `{}`: call the one you need, with no load.",
            have.join("`, `")
        )
    };
    format!(
        "No attached tool matches `{}`. `{ATTACHED_LOADER}` finds tools; it does not search the web, and \
         nothing was looked up.{have} Call it with no `query` to list the tools you can still load \
         ({members} tools). When no tool does what the person asked for, say so in your answer.",
        words.join(" ")
    )
}

/// The first line of `text`, at most [`LISTED_DESCRIPTION_CHARS`] characters.
fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if line.chars().count() <= LISTED_DESCRIPTION_CHARS {
        return line.to_owned();
    }
    let kept: String = line.chars().take(LISTED_DESCRIPTION_CHARS - 1).collect();
    format!("{}…", kept.trim_end())
}

/// What the model is told when it calls a member the run has not loaded.
fn not_loaded(tool: &str) -> String {
    format!(
        "`{tool}` is not loaded: it is a tool of a server attached to this conversation. Call \
         `{ATTACHED_LOADER}` with words from its name to load it; it is available from your next \
         call."
    )
}

impl AttachedGroup {
    /// The loader's call: search, page, and list or load.
    async fn load(&self, ctx: &ToolCtx, args: &Value) -> ToolOutput {
        let ask = match ask_of(args) {
            Ok(ask) => ask,
            Err(why) => return ToolOutput::error(format!("`{ATTACHED_LOADER}`: {why}.")),
        };
        let split = self.split(&ctx.source_ctx()).await;
        if split.members.is_empty() {
            return ToolOutput::error(
                "No server attached to this conversation has a tool to load. Go on with the tools \
                 you have.",
            );
        }
        let found = matches(&split.members, &ask.words);
        if found.is_empty() {
            return ToolOutput::text(nothing_found(
                &split.listing,
                &ask.words,
                split.members.len(),
            ));
        }
        let page: Vec<&ToolSpec> = found
            .iter()
            .skip(ask.offset)
            .take(ask.limit)
            .copied()
            .collect();
        let after = ask.offset.saturating_add(page.len());
        let more = found.len().saturating_sub(after);
        let tail = if more > 0 {
            format!("\n{more} more match: call again with `offset: {after}` to see them.")
        } else {
            String::new()
        };
        if page.is_empty() {
            return ToolOutput::text(format!(
                "{} attached tools match, and `offset: {}` is past them. Call again with a lower \
                 `offset`.",
                found.len(),
                ask.offset
            ));
        }
        let already = loaded_names(ctx.loaded());
        if ask.list_only {
            let lines: Vec<String> = page
                .iter()
                .map(|spec| {
                    let mark = if already.contains(&spec.name) {
                        " (loaded)"
                    } else {
                        ""
                    };
                    format!("- {}{mark}: {}", spec.name, first_line(&spec.description))
                })
                .collect();
            return ToolOutput::text(format!(
                "{} of {} matching attached tools, nothing loaded:\n{}{tail}",
                page.len(),
                found.len(),
                lines.join("\n")
            ));
        }
        let new: Vec<String> = page
            .iter()
            .map(|spec| spec.name.clone())
            .filter(|name| !already.contains(name))
            .collect();
        if new.is_empty() {
            let names: Vec<&str> = page.iter().map(|spec| spec.name.as_str()).collect();
            return ToolOutput::text(format!(
                "Already loaded: {}. Use them; do not load them again.{tail}",
                names.join(", ")
            ));
        }
        let mut loaded: Vec<Loaded> = ctx.loaded().to_vec();
        loaded.push(Loaded {
            loader: ATTACHED_LOADER.to_owned(),
            tools: new.clone(),
            note: NOTE.to_owned(),
            note_is_server: false,
        });
        ToolOutput::text(format!(
            "Loaded {}. They are available from your next call, added after the ones you have. \
             That call re-reads the whole prompt, because the tool list grew.{tail}",
            new.join(", ")
        ))
        .with_loaded(loaded)
    }
}

#[async_trait]
impl ToolSource for AttachedGroup {
    async fn specs(&self, ctx: &SourceCtx) -> Vec<ToolSpec> {
        self.listing(ctx).await.specs
    }

    /// The inner listing without the members the run has not loaded, and the loader when the
    /// group has a member. A loaded member stays with its note (a step the orchestrator reports,
    /// a timeout), so a call to it is carried out as the source said.
    async fn listing(&self, ctx: &SourceCtx) -> Listing {
        let Split { listing, members } = self.split(ctx).await;
        let loaded = loaded_names(ctx.loaded());
        let has_members = !members.is_empty();
        let held: Vec<&str> = members
            .iter()
            .filter(|spec| !loaded.contains(&spec.name))
            .map(|spec| spec.name.as_str())
            .collect();
        let mut specs: Vec<ToolSpec> = listing
            .specs
            .into_iter()
            .filter(|spec| !held.contains(&spec.name.as_str()))
            .collect();
        if has_members && !self.own.iter().any(|own| own == ATTACHED_LOADER) {
            specs.push(loader_spec());
        }
        let notes = listing
            .notes
            .into_iter()
            .filter(|note| !held.contains(&note.tool.as_str()))
            .collect();
        Listing {
            specs,
            notes,
            eager: listing.eager,
        }
    }

    fn declared(&self) -> Declared {
        match self.inner.declared() {
            Declared::All(mut names) => {
                if !names.iter().any(|name| name == ATTACHED_LOADER) {
                    names.push(ATTACHED_LOADER.to_owned());
                }
                Declared::All(names)
            }
            Declared::Unknown => Declared::Unknown,
        }
    }

    /// The loader recorded on the run's first turn, with the members a call could load now, so a
    /// compaction's recap says it is there.
    async fn loaders(&self, ctx: &SourceCtx) -> Vec<Loader> {
        let mut out = self.inner.loaders(ctx).await;
        let split = self.split(ctx).await;
        if !split.members.is_empty() {
            let loaded = loaded_names(ctx.loaded());
            out.push(Loader {
                name: ATTACHED_LOADER.to_owned(),
                holds: split
                    .members
                    .iter()
                    .map(|spec| spec.name.clone())
                    .filter(|name| !loaded.contains(name))
                    .collect(),
                note: NOTE.to_owned(),
                note_is_server: false,
            });
        }
        out
    }

    async fn loaded_by_task(&self, ctx: &SourceCtx) -> Vec<Loaded> {
        self.inner.loaded_by_task(ctx).await
    }

    /// Every name the run loaded through the group, listed this turn or not: an attached server
    /// that could not be listed for one turn (an expired grant, an endpoint that is down) is not a
    /// removal. A detached server's tool stays here and fails at the endpoint, which says why.
    async fn loaded_tools(&self, ctx: &SourceCtx) -> Option<Vec<String>> {
        let mut out = loaded_names(ctx.loaded());
        if let Some(inner) = self.inner.loaded_tools(ctx).await {
            for tool in inner {
                if !out.contains(&tool) {
                    out.push(tool);
                }
            }
        }
        Some(out)
    }

    async fn instructions(&self, ctx: &SourceCtx) -> Option<String> {
        self.inner.instructions(ctx).await
    }

    async fn appended_instructions(&self, ctx: &SourceCtx) -> Option<String> {
        self.inner.appended_instructions(ctx).await
    }

    async fn appended(&self, ctx: &SourceCtx) -> Vec<ToolSpec> {
        self.inner.appended(ctx).await
    }

    async fn refine(&self, ctx: &SourceCtx, specs: &mut [ToolSpec]) {
        self.inner.refine(ctx, specs).await;
    }

    /// A member the run has not loaded is refused, as it would be with no loader; what the inner
    /// source holds back is held back too.
    async fn withhold(&self, ctx: &SourceCtx, tools: &[&str]) -> Vec<Withheld> {
        let mut held = self.inner.withhold(ctx, tools).await;
        let candidates: Vec<&str> = tools
            .iter()
            .copied()
            .filter(|tool| *tool != ATTACHED_LOADER && !self.own.iter().any(|own| own == tool))
            .collect();
        if candidates.is_empty() {
            return held;
        }
        let split = self.split(ctx).await;
        let loaded = loaded_names(ctx.loaded());
        for tool in candidates {
            if split.member(tool).is_some()
                && !loaded.iter().any(|name| name == tool)
                && !held.iter().any(|one| one.tool == tool)
            {
                held.push(Withheld::unlisted(tool, not_loaded(tool)));
            }
        }
        held
    }

    fn access(&self, name: &str, args: &Value) -> ToolAccess {
        if name == ATTACHED_LOADER {
            // It reads the listing and records names: two loads of one turn are merged by the loop.
            return ToolAccess::Independent;
        }
        self.inner.access(name, args)
    }

    fn expects_repeat(&self, name: &str, taken: &[ToolSpec]) -> bool {
        self.inner.expects_repeat(name, taken)
    }

    async fn call(
        &self,
        ctx: &ToolCtx,
        name: &str,
        args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        if name == ATTACHED_LOADER && !self.own.iter().any(|own| own == ATTACHED_LOADER) {
            return Some(Ok(self.load(ctx, &args).await));
        }
        self.inner.call(ctx, name, args).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_llm_agent::ToolNote;
    use serde_json::Map;

    /// A source that lists fixed tools, two of them eager, and answers a call with its name.
    struct Fixed {
        specs: Vec<ToolSpec>,
        eager: Vec<&'static str>,
    }

    fn spec(name: &str, description: &str) -> ToolSpec {
        ToolSpec {
            name: name.to_owned(),
            description: description.to_owned(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn fixed() -> Fixed {
        Fixed {
            specs: vec![
                spec("turn_output", "Send the answer."),
                spec("websearch__search", "Search the web for pages."),
                spec("linear__create_issue", "Create an issue in Linear."),
                spec("linear__search_issues", "Search issues in Linear."),
                spec("notes__read", "Read a note of the person."),
            ],
            eager: vec!["turn_output", "websearch__search"],
        }
    }

    #[async_trait]
    impl ToolSource for Fixed {
        async fn specs(&self, ctx: &SourceCtx) -> Vec<ToolSpec> {
            self.listing(ctx).await.specs
        }
        async fn listing(&self, _ctx: &SourceCtx) -> Listing {
            let mut listing = Listing::new(self.specs.clone())
                .with_note(ToolNote::new("linear__create_issue").reporting_steps());
            for name in &self.eager {
                listing = listing.with_eager(*name);
            }
            listing
        }
        fn declared(&self) -> Declared {
            Declared::All(vec!["turn_output".into(), "*__*".into()])
        }
        async fn call(
            &self,
            _ctx: &ToolCtx,
            name: &str,
            _args: Value,
        ) -> Option<Result<ToolOutput, ToolError>> {
            Some(Ok(ToolOutput::text(format!("{name} ran"))))
        }
    }

    fn group(own: &[&str]) -> AttachedGroup {
        let own: Vec<String> = own.iter().map(|s| (*s).to_owned()).collect();
        AttachedGroup::new(Arc::new(fixed()), own)
    }

    fn mine(tools: &[&str]) -> Loaded {
        Loaded {
            loader: ATTACHED_LOADER.into(),
            tools: tools.iter().map(|s| (*s).to_owned()).collect(),
            note: NOTE.into(),
            note_is_server: false,
        }
    }

    fn names(specs: &[ToolSpec]) -> Vec<&str> {
        specs.iter().map(|spec| spec.name.as_str()).collect()
    }

    #[tokio::test]
    async fn the_first_request_has_the_eager_tools_and_the_loader_and_no_member() {
        let ctx = SourceCtx::detached(Map::new());
        let listing = group(&[]).listing(&ctx).await;
        assert_eq!(
            names(&listing.specs),
            ["turn_output", "websearch__search", ATTACHED_LOADER]
        );
        assert!(listing.notes.is_empty(), "a held member's note is not kept");
        assert_eq!(listing.eager, ["turn_output", "websearch__search"]);
    }

    #[tokio::test]
    async fn the_loader_is_constant_bytes_whatever_is_attached() {
        let ctx = SourceCtx::detached(Map::new());
        let one = group(&[]).listing(&ctx).await;
        let other = AttachedGroup::new(
            Arc::new(Fixed {
                specs: vec![spec("x__y", "another")],
                eager: Vec::new(),
            }),
            Vec::<String>::new(),
        )
        .listing(&ctx)
        .await;
        let loader = |l: &Listing| l.specs.iter().find(|s| s.name == ATTACHED_LOADER).cloned();
        assert_eq!(loader(&one), loader(&other));
    }

    #[tokio::test]
    async fn with_no_member_there_is_no_loader() {
        let ctx = SourceCtx::detached(Map::new());
        let only_eager = AttachedGroup::new(
            Arc::new(Fixed {
                specs: vec![spec("turn_output", "x"), spec("websearch__search", "y")],
                eager: vec!["turn_output", "websearch__search"],
            }),
            Vec::<String>::new(),
        );
        let listing = only_eager.listing(&ctx).await;
        assert_eq!(names(&listing.specs), ["turn_output", "websearch__search"]);
        assert!(only_eager.loaders(&ctx).await.is_empty());
    }

    #[tokio::test]
    async fn an_own_tool_of_the_same_name_is_never_a_member() {
        let ctx = SourceCtx::detached(Map::new());
        let group = group(&["notes__read"]);
        let listing = group.listing(&ctx).await;
        assert!(names(&listing.specs).contains(&"notes__read"));
        assert!(group.withhold(&ctx, &["notes__read"]).await.is_empty());
    }

    #[tokio::test]
    async fn a_member_the_run_did_not_load_is_refused_and_a_loaded_one_is_offered_with_its_note() {
        let ctx = SourceCtx::detached(Map::new());
        let group = group(&[]);
        let held = group.withhold(&ctx, &["linear__create_issue"]).await;
        assert_eq!(held.len(), 1);
        assert!(held[0].is_unlisted());
        assert!(
            held[0].reason.contains(ATTACHED_LOADER),
            "{}",
            held[0].reason
        );
        assert!(
            group
                .withhold(&ctx, &["websearch__search"])
                .await
                .is_empty()
        );

        let ctx = ctx.with_loaded(vec![mine(&["linear__create_issue"])]);
        assert!(
            group
                .withhold(&ctx, &["linear__create_issue"])
                .await
                .is_empty()
        );
        let listing = group.listing(&ctx).await;
        assert!(names(&listing.specs).contains(&"linear__create_issue"));
        assert!(!names(&listing.specs).contains(&"linear__search_issues"));
        assert_eq!(listing.notes.len(), 1, "the loaded member keeps its note");
    }

    #[tokio::test]
    async fn the_loaded_set_holds_every_loaded_name_listed_or_not() {
        let ctx = SourceCtx::detached(Map::new()).with_loaded(vec![mine(&["gone__tool"])]);
        assert_eq!(
            group(&[]).loaded_tools(&ctx).await,
            Some(vec!["gone__tool".to_owned()])
        );
    }

    #[test]
    fn the_arguments_are_checked() {
        assert_eq!(
            ask_of(&json!({})).unwrap(),
            Ask {
                words: vec![],
                offset: 0,
                limit: ATTACHED_PAGE,
                list_only: false
            }
        );
        assert_eq!(
            ask_of(&json!({"query": "Linear issues!", "limit": 2, "list_only": true}))
                .unwrap()
                .words,
            ["linear", "issues"]
        );
        assert!(ask_of(&json!({"limit": 0})).is_err());
        assert!(ask_of(&json!({"limit": 26})).is_err());
        assert!(ask_of(&json!({"offset": -1})).is_err());
        assert!(ask_of(&json!({"query": 3})).is_err());
        assert!(ask_of(&json!({"what": 1})).is_err());
        assert!(ask_of(&json!({"query": "x".repeat(201)})).is_err());
    }

    #[test]
    fn the_best_match_comes_first() {
        let members = vec![
            spec("linear__create_issue", "Create an issue in Linear."),
            spec("linear__search_issues", "Search issues in Linear."),
            spec("notes__read", "Read a note."),
        ];
        let found = matches(&members, &["search".into(), "issue".into()]);
        assert_eq!(
            found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["linear__search_issues", "linear__create_issue"]
        );
        assert_eq!(matches(&members, &[]).len(), 3);
        assert!(matches(&members, &["calendar".into()]).is_empty());
    }

    fn tool_ctx(loaded: Vec<Loaded>) -> ToolCtx {
        ToolCtx::detached(ATTACHED_LOADER, "call-1", Arc::new(adam_runtime::NoopSink))
            .with_loaded(loaded)
    }

    #[tokio::test]
    async fn a_load_records_the_names_of_its_page_and_list_only_records_nothing() {
        let group = group(&[]);
        let listed = group
            .call(
                &tool_ctx(vec![]),
                ATTACHED_LOADER,
                json!({"query": "linear", "list_only": true}),
            )
            .await
            .unwrap()
            .unwrap();
        assert!(!listed.is_error);
        assert!(listed.loaded.is_empty());
        assert!(
            listed.content.contains("linear__create_issue"),
            "{}",
            listed.content
        );

        let out = group
            .call(
                &tool_ctx(vec![]),
                ATTACHED_LOADER,
                json!({"query": "linear", "limit": 1}),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(out.loaded, [mine(&["linear__create_issue"])]);
        assert!(out.content.contains("1 more match"), "{}", out.content);

        let again = group
            .call(
                &tool_ctx(vec![mine(&["linear__create_issue"])]),
                ATTACHED_LOADER,
                json!({"query": "linear"}),
            )
            .await
            .unwrap()
            .unwrap();
        let last = again.loaded.last().unwrap();
        assert_eq!(
            last.tools,
            ["linear__search_issues"],
            "only what is new is recorded"
        );
    }

    #[tokio::test]
    async fn the_loader_never_offers_an_eager_tool_and_a_member_call_reaches_the_source() {
        let group = group(&[]);
        let out = group
            .call(&tool_ctx(vec![]), ATTACHED_LOADER, json!({"query": "web"}))
            .await
            .unwrap()
            .unwrap();
        assert!(
            out.loaded.is_empty(),
            "websearch__search is eager, not a member"
        );
        let ran = group
            .call(&tool_ctx(vec![]), "linear__create_issue", json!({}))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ran.content, "linear__create_issue ran");
    }

    /// Seen live: a small model asked the loader about the person's topic, read "no tool matches" and answered from memory.
    #[tokio::test]
    async fn a_topic_instead_of_a_tool_is_answered_with_the_tools_there_are() {
        let group = group(&[]);
        let ask = |query: &'static str| {
            let group = &group;
            async move {
                group
                    .call(
                        &tool_ctx(vec![]),
                        ATTACHED_LOADER,
                        json!({ "query": query }),
                    )
                    .await
                    .unwrap()
                    .unwrap()
            }
        };
        let out = ask("Flutter framework mobile desktop cross platform").await;
        assert!(out.loaded.is_empty());
        for part in [
            "nothing was looked up",
            "You already have `websearch__search`",
            "3 tools",
            "say so in your answer",
        ] {
            assert!(out.content.contains(part), "{part}: {}", out.content);
        }
        assert!(!out.content.contains("turn_output"), "{}", out.content);

        // With no attached tool in the first request, there is nothing to point to.
        let bare = AttachedGroup::new(
            Arc::new(Fixed {
                specs: vec![spec("turn_output", "x"), spec("notes__read", "y")],
                eager: vec!["turn_output"],
            }),
            Vec::<String>::new(),
        );
        let out = bare
            .call(
                &tool_ctx(vec![]),
                ATTACHED_LOADER,
                json!({"query": "tauri"}),
            )
            .await
            .unwrap()
            .unwrap();
        assert!(!out.content.contains("already have"), "{}", out.content);
        assert!(out.content.contains("say so in your answer"));
    }

    #[test]
    fn the_declared_set_names_the_loader() {
        assert_eq!(
            group(&[]).declared(),
            Declared::All(vec![
                "turn_output".into(),
                "*__*".into(),
                ATTACHED_LOADER.into()
            ])
        );
    }
}
