//! Tool groups and their loaders (ADR 0066).
//!
//! A **group** is a named set of tools that load together. Every group the agent may load is
//! announced by one generated tool, `load__group__<name>`: its call appends the group's tools to
//! the run's loaded set, and the loop offers them on the next request **after every other tool**,
//! never inserted, so the request before stays a byte prefix of the one after (ADR 0044, decision
//! 1). A group whose members the agent was not given — a `tools:` allow-list narrowed them, or the
//! deployment withheld them — has **no loader**: lazy never widens access, and a forbidden tool is
//! in no loader, so its existence is not revealed.
//!
//! The group's tools are the agent's own tools, withheld by [`Groups`] until the group is loaded.
//! A group whose [`keywords`](Group::keywords) the run's task holds is loaded **before the first
//! model call**, the way `mcp.json`'s `when` was: the task is the same text at every turn and at
//! every call, so the tools array does not move and `tools_appended` records nothing.
//!
//! The loader's own schema and description are constants (the group's name and its short note, never
//! a member count), so the tool list of a run never depends on what a group happens to hold. A
//! group the **task** loads is the `when` behaviour: its tools stand where the agent's list puts
//! them and its note reaches the first request's prompt. A group the run loads during itself says
//! its note in the load's result, so the prompt does not grow mid-run.

use std::sync::Arc;

use adam_llm_agent::{
    Declared, DynTool, Loaded, Loader, SourceCtx, StepStyle, Tool, ToolAccess, ToolCtx, ToolError,
    ToolOutput, ToolSource, Withheld,
};
use adam_model::ToolSpec;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::error::{Error, Origin};

/// The most characters a group's name holds: the rule `mcp.json`'s loader applies to a `when`
/// server's name, because that name becomes its group's name.
pub const MAX_GROUP_NAME_CHARS: usize = adam_agent_fs::MAX_GROUP_NAME_CHARS;

/// The most keywords a group may hold: the bound of `mcp.json`'s `when`
/// (`adam_agent_fs::MAX_WHEN_KEYWORDS`).
pub const MAX_KEYWORDS: usize = 16;
/// The longest keyword a group may hold, in characters: the bound of `mcp.json`'s `when`
/// (`adam_agent_fs::MAX_WHEN_KEYWORD_CHARS`).
pub const MAX_KEYWORD_CHARS: usize = 64;

/// The prefix of a group loader's tool name: the one constant `adam-llm-agent` exports, so the
/// state's migration and the assembly cannot disagree.
pub const GROUP_LOADER_PREFIX: &str = adam_llm_agent::GROUP_LOADER_PREFIX;

/// A named set of tools that load together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The group's name: `^[a-z0-9]+(_[a-z0-9]+)*$`, at most [`MAX_GROUP_NAME_CHARS`] characters.
    pub name: String,
    /// What the group's tools are for: the text a load's result says, in full.
    pub note: String,
    /// The note as a compaction's recap keeps it: one line, at most
    /// [`adam_llm_agent::MAX_LOADED_NOTE_BYTES`] bytes.
    pub short_note: String,
    /// Whether the loader searches the group (S2; refused until then).
    pub searchable: bool,
    /// The words that load the group before the first call, any one of which the task may hold.
    pub keywords: Vec<String>,
    /// The tools it holds, in the order the request offers them.
    pub members: Vec<String>,
    /// The MCP server whose `when` made this group, if it came from one: its name is the group's
    /// name, and its note is the server's own words (labelled in a compaction's recap).
    pub server: Option<String>,
}

impl Group {
    /// A group of `members`, with `note` as what its loader says it is for.
    pub fn new(name: impl Into<String>, note: impl Into<String>, members: Vec<String>) -> Self {
        let note = note.into();
        Self {
            name: name.into(),
            short_note: short_note(&note),
            note,
            searchable: false,
            keywords: Vec::new(),
            members,
            server: None,
        }
    }

    /// The group an MCP server's `when` makes: named after the server, its note the server's words.
    pub fn for_server(
        server: impl Into<String>,
        note: impl Into<String>,
        members: Vec<String>,
    ) -> Self {
        let server = server.into();
        let mut group = Self::new(server.clone(), note, members);
        group.server = Some(server);
        group
    }

    /// The words that load it before the first call.
    #[must_use]
    pub fn with_keywords(mut self, keywords: Vec<String>) -> Self {
        self.keywords = keywords;
        self
    }

    /// A searchable group (S2; [`Groups::bind`] refuses it until then).
    #[must_use]
    pub fn searchable(mut self) -> Self {
        self.searchable = true;
        self
    }

    /// The name of the loader that loads it.
    pub fn loader(&self) -> String {
        format!("{GROUP_LOADER_PREFIX}{}", self.name)
    }

    /// Whether a run whose task is `task` loads it before the first call: any keyword is held by
    /// the task, ignoring case. No task matches nothing.
    fn matches(&self, task: Option<&str>) -> bool {
        match task {
            Some(task) => {
                let task = task.to_lowercase();
                self.keywords
                    .iter()
                    .any(|word| !word.is_empty() && task.contains(&word.to_lowercase()))
            }
            None => false,
        }
    }
}

/// `note` as one line, at most [`SHORT_NOTE_MAX_BYTES`], ending with an ellipsis when cut: the one
/// rule, from `adam-llm-agent`, so a note the loop receives and a note a group builds are bounded
/// the same way.
fn short_note(note: &str) -> String {
    adam_llm_agent::loaded_note(note)
}

/// Whether `name` is a group name: `^[a-z0-9]+(_[a-z0-9]+)*$`, at most [`MAX_GROUP_NAME_CHARS`].
pub fn name_fits(name: &str) -> bool {
    adam_agent_fs::group_name_fits(name)
}

/// Whether `keywords` are within the bounds `mcp.json`'s `when` sets: 1 to [`MAX_KEYWORDS`], each
/// 1 to [`MAX_KEYWORD_CHARS`] characters with no control or format character.
pub fn keywords_fit(keywords: &[String]) -> bool {
    (1..=MAX_KEYWORDS).contains(&keywords.len())
        && keywords.iter().all(|word| {
            let count = word.chars().count();
            (1..=MAX_KEYWORD_CHARS).contains(&count)
                && !word.chars().any(adam_agent_fs::is_format_or_control)
        })
}

/// The groups of one agent, and the source that withholds their members until they are loaded.
#[derive(Debug, Clone, Default)]
pub struct Groups {
    /// The groups with at least one member the agent was given, in name order.
    groups: Vec<Group>,
    /// The spec of every member, by name: what a load appends.
    specs: Vec<(String, ToolSpec)>,
}

impl Groups {
    /// The groups `defs` as this agent can offer them: every member the agent was not given
    /// (`given`, the names of its own tools) is dropped, and a group left empty has no loader.
    ///
    /// A name that does not fit [`name_fits`], two groups with one name, a searchable group (S2 is
    /// not built yet) and a loader whose name is already a tool of the agent are refused.
    pub fn bind(
        origin: &Origin,
        defs: Vec<Group>,
        given: &[(String, DynTool)],
    ) -> Result<Self, Error> {
        let mut groups: Vec<Group> = Vec::new();
        let mut specs: Vec<(String, ToolSpec)> = Vec::new();
        for mut group in defs {
            if !name_fits(&group.name) {
                return Err(Error::GroupName {
                    origin: origin.clone(),
                    group: group.name,
                    reason: if group.server.is_some() {
                        "an MCP server with a `when` has its name as its group's name: lowercase \
                         letters and digits, single underscores between them, at most 40 \
                         characters; rename the server"
                    } else {
                        "a group's name is lowercase letters and digits, single underscores \
                         between them, at most 40 characters"
                    },
                });
            }
            if !group.keywords.is_empty() && !keywords_fit(&group.keywords) {
                return Err(Error::GroupName {
                    origin: origin.clone(),
                    group: group.name,
                    reason: "a group has 1 to 16 keywords, each 1 to 64 characters with no control \
                             or format character",
                });
            }
            if group.searchable {
                return Err(Error::SearchableGroup {
                    origin: origin.clone(),
                    group: group.name,
                });
            }
            if groups.iter().any(|one| one.name == group.name) {
                return Err(Error::GroupName {
                    origin: origin.clone(),
                    group: group.name,
                    reason: "another group has this name",
                });
            }
            if given.iter().any(|(tool, _)| *tool == group.loader()) {
                return Err(Error::ReservedLoaderName {
                    origin: origin.clone(),
                    tool: group.loader(),
                });
            }
            let mut kept: Vec<String> = Vec::new();
            for member in group.members.drain(..) {
                if let Some((_, tool)) = given.iter().find(|(name, _)| name == &member) {
                    if !specs.iter().any(|(name, _)| name == &member) {
                        specs.push((member.clone(), tool.spec()));
                    }
                    kept.push(member);
                }
            }
            group.members = kept;
            // A tool in two groups would be refused by one group's loader and offered by the
            // other's: a load must append it once, from one group.
            if let Some((tool, first)) = group.members.iter().find_map(|member| {
                groups
                    .iter()
                    .find(|one| one.members.contains(member))
                    .map(|one| (member.clone(), one.name.clone()))
            }) {
                return Err(Error::GroupOverlap {
                    origin: origin.clone(),
                    tool,
                    first,
                    second: group.name,
                });
            }
            if group.members.is_empty() {
                // Nothing this agent may load: no loader, so its existence is not revealed.
                continue;
            }
            groups.push(group);
        }
        groups.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { groups, specs })
    }

    /// The loaders of the groups the agent can offer, in name order, before the task is read: the
    /// catalogue S2/S3 and the tests read. The run-time path is [`ToolSource::loaders`], which
    /// leaves out the groups the task already loads.
    pub fn declared_loaders(&self) -> Vec<Loader> {
        self.groups
            .iter()
            .map(|group| Loader {
                name: group.loader(),
                holds: group.members.clone(),
                note: group.short_note.clone(),
                note_is_server: group.server.is_some(),
            })
            .collect()
    }

    /// One loader tool per group, in name order: the tools the agent gets in addition to its own.
    pub fn loader_tools(&self) -> Vec<(String, DynTool)> {
        self.groups
            .iter()
            .map(|group| {
                let name = group.loader();
                let tool: DynTool = Arc::new(GroupLoader {
                    group: group.clone(),
                });
                (name, tool)
            })
            .collect()
    }

    /// The group whose loader is `loader`, if one is.
    fn group_of(&self, loader: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.loader() == loader)
    }

    /// Whether `group` is loaded for this run: the run loaded it, or the task holds one of its
    /// keywords.
    fn is_loaded(&self, group: &Group, ctx: &SourceCtx) -> bool {
        group.matches(ctx.task()) || ctx.loaded().iter().any(|one| one.loader == group.loader())
    }

    /// The spec of `member`, if it is one of the group's tools this agent has.
    fn spec(&self, member: &str) -> Option<&ToolSpec> {
        self.specs
            .iter()
            .find(|(name, _)| name == member)
            .map(|(_, spec)| spec)
    }
}

/// What the model is told when it calls a tool of a group that is not loaded.
fn reason(group: &Group, tool: &str) -> String {
    let words: Vec<&str> = group.keywords.iter().take(8).map(String::as_str).collect();
    let more = group.keywords.len().saturating_sub(words.len());
    let when = match (words.is_empty(), more) {
        (true, _) => String::new(),
        (false, 0) => format!(
            ", which the task loads when it mentions one of its keywords ({})",
            words.join(", ")
        ),
        (false, n) => format!(
            ", which the task loads when it mentions one of its keywords ({} and {n} more)",
            words.join(", ")
        ),
    };
    format!(
        "`{tool}` is not loaded for this run: it belongs to the group `{}`{when}. Call `{}` to load \
         the group, and its tools are available from your next call.",
        group.name,
        group.loader()
    )
}

/// What the model is told when it calls a loaded tool that a request did not carry.
fn removed(tool: &str) -> String {
    format!(
        "`{tool}` was loaded earlier and is not available in this conversation now: the request \
         that followed left it out. Do not call it again; use what you have."
    )
}

#[async_trait]
impl ToolSource for Groups {
    async fn specs(&self, _ctx: &SourceCtx) -> Vec<ToolSpec> {
        // The tools are the agent's own (`bind` put them there); this source only decides which of
        // them a run may see.
        Vec::new()
    }

    /// The tools the groups can offer, each once: every member (an own tool of the agent, withheld
    /// until its group is loaded) and every group's loader (an own tool too). It reads nothing of the
    /// run, so a group the task loads and one it does not answer the same names, and a session's set
    /// of tools is complete (ADR 0054 decision 4).
    ///
    /// Today this repeats what the node already binds — the members are filtered to its own tools
    /// and the loaders are added to them — so it adds no name. It must stay that way: a name here
    /// that the node cannot offer would make the set look complete while the check accepts a tool
    /// that never arrives.
    fn declared(&self) -> Declared {
        let mut names: Vec<String> = Vec::new();
        for group in &self.groups {
            let loader = group.loader();
            for name in std::iter::once(&loader).chain(group.members.iter()) {
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        Declared::All(names)
    }

    /// The notes of the groups the **task** loaded, in name order: the `when` behaviour, whose
    /// instructions reached the prompt of a matching run. A group the run loads during itself is
    /// not here: its note is in the load's result, so the prompt does not grow mid-run.
    async fn instructions(&self, ctx: &SourceCtx) -> Option<String> {
        let sections: Vec<(String, String)> = self
            .groups
            .iter()
            .filter(|group| group.matches(ctx.task()))
            .map(|group| (group.name.clone(), group.note.clone()))
            .collect();
        let text = crate::mcp::join_sections(&sections);
        (!text.is_empty()).then_some(text)
    }

    async fn loaders(&self, ctx: &SourceCtx) -> Vec<Loader> {
        // A group the task already loads is loaded, not available: it is not a loader to call.
        let removed = ctx.removed_tools();
        self.groups
            .iter()
            .filter(|group| !group.matches(ctx.task()))
            .map(|group| Loader {
                name: group.loader(),
                holds: group
                    .members
                    .iter()
                    .filter(|member| !removed.contains(member))
                    .cloned()
                    .collect(),
                note: group.short_note.clone(),
                note_is_server: group.server.is_some(),
            })
            .collect()
    }

    /// The loaded tools the groups still hold, minus the journaled removals: a member the group no
    /// longer has is a permanent removal; one the tier hides on this message is still here.
    async fn loaded_tools(&self, ctx: &SourceCtx) -> Option<Vec<String>> {
        let removed = ctx.removed_tools();
        let mut out = Vec::new();
        for group in &self.groups {
            if !self.is_loaded(group, ctx) {
                continue;
            }
            for member in &group.members {
                if !removed.contains(member) && !out.contains(member) {
                    out.push(member.clone());
                }
            }
        }
        Some(out)
    }

    /// The groups the task loaded, with their members and short notes: journaled on the run's
    /// first turn, so a compaction's recap names them. They record no growth: their tools were
    /// never withheld.
    async fn loaded_by_task(&self, ctx: &SourceCtx) -> Vec<Loaded> {
        let removed = ctx.removed_tools();
        self.groups
            .iter()
            .filter(|group| group.matches(ctx.task()))
            .map(|group| Loaded {
                loader: group.loader(),
                tools: group
                    .members
                    .iter()
                    .filter(|member| !removed.contains(member))
                    .cloned()
                    .collect(),
                note: group.short_note.clone(),
                note_is_server: group.server.is_some(),
            })
            .collect()
    }

    async fn withhold(&self, ctx: &SourceCtx, tools: &[&str]) -> Vec<Withheld> {
        let mut held = Vec::new();
        for tool in tools {
            if ctx.removed_tools().iter().any(|removed| removed == tool) {
                held.push(Withheld::unlisted(*tool, removed(tool)));
                continue;
            }
            let Some(group) = self
                .groups
                .iter()
                .find(|group| group.members.iter().any(|member| member == tool))
            else {
                continue;
            };
            if !self.is_loaded(group, ctx) {
                held.push(Withheld::unlisted(*tool, reason(group, tool)));
            }
        }
        held
    }

    /// The tools of the groups the run loaded, in the order it loaded them: a load appends to the
    /// tools array, never inserts into it. A group the **task** loaded is not here: its tools were
    /// never withheld, so they stand where the agent's own list puts them, as `mcp.json`'s `when`
    /// always did. A member a request did not carry earlier is not offered again.
    async fn appended(&self, ctx: &SourceCtx) -> Vec<ToolSpec> {
        let removed = ctx.removed_tools();
        let mut out: Vec<ToolSpec> = Vec::new();
        let mut push = |member: &String| {
            if removed.contains(member) || out.iter().any(|spec| spec.name == *member) {
                return;
            }
            if let Some(spec) = self.spec(member) {
                out.push(spec.clone());
            }
        };
        for loaded in ctx.loaded() {
            if let Some(group) = self.group_of(&loaded.loader) {
                // A task-loaded group is journaled in `loaded` for the recap, but its tools were
                // never withheld: they stand where the agent's own list puts them, not appended.
                if group.matches(ctx.task()) {
                    continue;
                }
                for member in &group.members {
                    push(member);
                }
            }
        }
        out
    }

    async fn call(
        &self,
        _ctx: &ToolCtx,
        _name: &str,
        _args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        // Every tool is an own tool of the agent: the agent calls it, not this source.
        None
    }
}

/// The fixed `load__group__<name>` tool of one group.
pub(crate) struct GroupLoader {
    group: Group,
}

/// The loader's description: the group's name and short note, never a member count, so the tool
/// list of a run is the same bytes whatever the group holds.
fn description(group: &Group) -> String {
    let what = if group.short_note.is_empty() {
        format!("the `{}` group of tools", group.name)
    } else {
        format!("the `{}` group: {}", group.name, group.short_note)
    };
    format!(
        "Load {what}. Its tools are available from your next call, added after the ones you have. \
         Call it when the task needs them; a group already loaded is refused, and the call costs \
         one full re-read of the prompt."
    )
}

#[async_trait]
impl Tool for GroupLoader {
    /// Loads state; it touches no file.
    fn access(&self, _args: &Value) -> ToolAccess {
        ToolAccess::Independent
    }

    fn step_style(&self) -> StepStyle {
        StepStyle::default().with_label("Load a group of tools")
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.group.loader(),
            description: description(&self.group),
            parameters: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        }
    }

    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        let loader = self.group.loader();
        if ctx.loaded().iter().any(|one| one.loader == loader) {
            return Ok(ToolOutput::error(format!(
                "The group `{}` is already loaded (this run loaded it): its tools are available \
                 ({}). Do not load it again.",
                self.group.name,
                self.group.members.join(", ")
            )));
        }
        if self.group.matches(ctx.task()) {
            return Ok(ToolOutput::error(format!(
                "The group `{}` is already loaded (the task mentions one of its keywords): its \
                 tools are available ({}). Do not load it again.",
                self.group.name,
                self.group.members.join(", ")
            )));
        }
        let mut loaded: Vec<Loaded> = ctx.loaded().to_vec();
        loaded.push(Loaded {
            loader,
            tools: self.group.members.clone(),
            note: self.group.short_note.clone(),
            note_is_server: self.group.server.is_some(),
        });
        let mut text = format!(
            "Loaded the group `{}`. Its tools are available from your next call, added after the \
             ones you have: {}.",
            self.group.name,
            self.group.members.join(", ")
        );
        if !self.group.note.is_empty() {
            text.push('\n');
            text.push_str(&self.group.note);
        }
        text.push_str(
            "\nThat call re-reads the whole prompt, because the tool list grew: it is slower than \
             the calls before it.",
        );
        Ok(ToolOutput::text(text).with_loaded(loaded))
    }
}

/// The name of the one tool that finds the tools behind every group (ADR 0066 amended, ADR 0115).
pub const FIND_TOOLS: &str = "find_tools";

/// Whether a group scoring `score` is close enough to the best group, which scored `top`, to load with it: at least three
/// quarters of it. An agent's own query "read a web page" scored its web group 14, its helpers group 9 (the word "read" in
/// `subagent_read`, "paged") and its plan group 1: only the web group is what the query asked for.
fn within_reach(top: usize, score: usize) -> bool {
    score * 4 >= top * 3
}

/// The most groups one `find_tools` call may load: a find loads whole groups, and a loose query
/// must not load every group at once.
pub const MAX_FIND_GROUPS: usize = 3;

/// `find_tools`: the one loader that searches every group of the agent. The model says what it
/// needs; the tool ranks the groups it has not loaded by how much their tools' names and
/// descriptions share with the words, loads the best few (at most [`MAX_FIND_GROUPS`]) and says
/// what it added. A query that matches nothing says which groups exist.
///
/// Its description names the groups the agent was bound with and the line each is for, and never a
/// member or a count: it is fixed at bind, so the first request of a run does not move when a
/// server is attached later. The loads are the ones [`GroupLoader`] makes (`load__group__<name>`):
/// the same journaled entry, the same append-only growth of the tools array (ADR 0044).
pub(crate) struct FindTools {
    groups: Vec<Arc<Groups>>,
    description: String,
}

impl FindTools {
    /// The tool over `groups`, or `None` when they hold no group.
    pub(crate) fn new(groups: Vec<Arc<Groups>>) -> Option<Self> {
        let mut named: Vec<(&str, &str)> = groups
            .iter()
            .flat_map(|g| g.groups.iter())
            .map(|group| (group.name.as_str(), group.short_note.as_str()))
            .collect();
        if named.is_empty() {
            return None;
        }
        named.sort_unstable();
        let list: Vec<String> = named
            .iter()
            .map(|(name, note)| {
                if note.is_empty() {
                    format!("`{name}`")
                } else {
                    format!("`{name}` ({note})")
                }
            })
            .collect();
        let description = format!(
            "Find tools you do not have yet, and load them. Say what you need to do in a few \
             words (\"draw a table\", \"write a plan\", \"search the web\"); the best matching \
             groups of tools are loaded, at most {MAX_FIND_GROUPS} at a time, and the result says \
             what was added. They are available from your next call. Groups you can find: {}.",
            list.join(", ")
        );
        Some(Self {
            groups,
            description,
        })
    }

    /// Every group the tool searches, with the `Groups` that holds its members' specs.
    fn all(&self) -> impl Iterator<Item = (&Groups, &Group)> {
        self.groups.iter().flat_map(|groups| {
            groups
                .groups
                .iter()
                .map(move |group| (groups.as_ref(), group))
        })
    }
}

/// The lower-case words of `text` of two characters or more.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2)
        .map(str::to_owned)
        .collect()
}

/// Whether `name` matches `pattern`, where `*` stands for any run of characters.
fn glob_matches(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !name.starts_with(first) || name.len() < first.len() + last.len() || !name.ends_with(last) {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

/// What this run may see of the tools of a group: the person's own limits, read where the search
/// can read them. A tool above the run's access tier, one the session's `tools` list leaves out
/// or its `denyTools` names is not the person's to have, so the search neither loads a group for
/// it nor names it. (The loop holds such a tool back whatever a load adds; this keeps its name,
/// and a group that holds nothing else, out of what the model reads.)
struct Allowed {
    #[cfg(feature = "sessions")]
    tier: adam_a2a::AccessTier,
    only: Option<Vec<String>>,
    deny: Vec<String>,
}

impl Allowed {
    fn of(ctx: &ToolCtx) -> Self {
        let entry = ctx.context(adam_llm_agent::SESSION_TOOLS_CONTEXT_KEY);
        let list = |key: &str| -> Option<Vec<String>> {
            entry?.get(key)?.as_array().map(|names| {
                names
                    .iter()
                    .filter_map(|n| n.as_str().map(str::to_owned))
                    .collect()
            })
        };
        Self {
            #[cfg(feature = "sessions")]
            tier: crate::tier::named_in_context(ctx.context_map())
                .unwrap_or(crate::tier::DEFAULT_TIER),
            only: list("tools"),
            deny: list("denyTools").unwrap_or_default(),
        }
    }

    fn lets(&self, tool: &str) -> bool {
        #[cfg(feature = "sessions")]
        if crate::tier::needs(tool) > self.tier {
            return false;
        }
        !self.deny.iter().any(|p| glob_matches(p, tool))
            && self
                .only
                .as_ref()
                .is_none_or(|only| only.iter().any(|p| glob_matches(p, tool)))
    }
}

#[async_trait]
impl Tool for FindTools {
    /// Loads state; it touches no file.
    fn access(&self, _args: &Value) -> ToolAccess {
        ToolAccess::Independent
    }

    fn step_style(&self) -> StepStyle {
        StepStyle::default().with_label("Find tools")
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: FIND_TOOLS.to_owned(),
            description: self.description.clone(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "What you need to do, in a few words."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "At most this many groups to load (1 to 3)."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
        }
    }

    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let Some(query) = args
            .get("query")
            .and_then(Value::as_str)
            .filter(|q| !q.trim().is_empty())
        else {
            return Ok(ToolOutput::error(
                "`query` is the words for what you need to do; give a few.",
            ));
        };
        let limit = args
            .get("limit")
            .and_then(Value::as_i64)
            .map_or(MAX_FIND_GROUPS, |n| {
                usize::try_from(n).unwrap_or(1).clamp(1, MAX_FIND_GROUPS)
            });
        let terms = words(query);
        let allowed = Allowed::of(ctx);
        let loaded_now: Vec<Loaded> = ctx.loaded().to_vec();
        let is_loaded = |group: &Group| {
            group.matches(ctx.task()) || loaded_now.iter().any(|one| one.loader == group.loader())
        };
        // A group none of whose tools the person lets this run have does not exist for the model.
        let offered =
            |group: &Group| !is_loaded(group) && group.members.iter().any(|m| allowed.lets(m));
        // Score: how many of the query's words the group's name, its line and each member's name
        // and description hold. A word in a member's name counts double.
        let mut ranked: Vec<(usize, &Groups, &Group)> = Vec::new();
        for (groups, group) in self.all() {
            if !offered(group) {
                continue;
            }
            let mut score = 0usize;
            let own = format!("{} {}", group.name, group.short_note).to_lowercase();
            for term in &terms {
                if own.contains(term.as_str()) {
                    score += 2;
                }
                for member in group.members.iter().filter(|m| allowed.lets(m)) {
                    if member.to_lowercase().contains(term.as_str()) {
                        score += 2;
                    }
                    if let Some(spec) = groups.spec(member)
                        && spec.description.to_lowercase().contains(term.as_str())
                    {
                        score += 1;
                    }
                }
            }
            if score > 0 {
                ranked.push((score, groups, group));
            }
        }
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.name.cmp(&b.2.name)));
        // A group loads only when it is about as good a match as the best: a query that names one
        // thing must not drag in the groups that share one of its words by chance.
        if let Some(top) = ranked.first().map(|(score, _, _)| *score) {
            ranked.retain(|(score, _, _)| within_reach(top, *score));
        }
        ranked.truncate(limit);
        if ranked.is_empty() {
            let not_loaded: Vec<String> = self
                .all()
                .filter(|(_, group)| offered(group))
                .map(|(_, group)| {
                    if group.short_note.is_empty() {
                        format!("`{}`", group.name)
                    } else {
                        format!("`{}` ({})", group.name, group.short_note)
                    }
                })
                .collect();
            let text = if not_loaded.is_empty() {
                format!(
                    "No group of tools matches \"{query}\", and there is nothing more you can load: what you have is all there is."
                )
            } else {
                format!(
                    "No group of tools matches \"{query}\". The groups you can load are: {}. \
                     Try other words. Tools of a server the person attached are behind \
                     `load__group__mine`, if you have it.",
                    not_loaded.join(", ")
                )
            };
            return Ok(ToolOutput::text(text));
        }
        let mut loaded = loaded_now;
        let mut text = String::from(
            "Loaded the groups below. Their tools are available from your next call, added after \
             the ones you have.\n",
        );
        for (_, _, group) in &ranked {
            loaded.push(Loaded {
                loader: group.loader(),
                tools: group.members.clone(),
                note: group.short_note.clone(),
                note_is_server: group.server.is_some(),
            });
            let shown: Vec<&str> = group
                .members
                .iter()
                .map(String::as_str)
                .filter(|m| allowed.lets(m))
                .collect();
            text.push_str(&format!("\n`{}`: {}", group.name, shown.join(", ")));
            if !group.note.is_empty() {
                text.push('\n');
                text.push_str(&group.note);
            }
        }
        text.push_str(
            "\nThat call re-reads the whole prompt, because the tool list grew: it is slower than \
             the calls before it.",
        );
        Ok(ToolOutput::text(text).with_loaded(loaded))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_find_keeps_only_the_groups_close_to_the_best_score() {
        // The scores of the query "read a web page" on a desktop agent's real groups.
        let scores = [14usize, 9, 1, 0];
        let kept: Vec<usize> = scores
            .into_iter()
            .filter(|score| super::within_reach(14, *score))
            .collect();
        assert_eq!(kept, [14]);
        // Two groups that both answer the query load together, and a tie loads both.
        assert!(super::within_reach(10, 8));
        assert!(super::within_reach(6, 6));
        assert!(!super::within_reach(10, 7));
    }

    use super::*;

    const SHORT_NOTE_MAX_BYTES: usize = adam_llm_agent::MAX_LOADED_NOTE_BYTES;

    fn spec(name: &str) -> ToolSpec {
        ToolSpec {
            name: name.to_owned(),
            description: format!("the {name} tool"),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }

    fn given(names: &[&str]) -> Vec<(String, DynTool)> {
        names
            .iter()
            .map(|name| {
                let tool: DynTool = Arc::new(Fixed((*name).to_owned()));
                ((*name).to_owned(), tool)
            })
            .collect()
    }

    struct Fixed(String);

    #[async_trait]
    impl Tool for Fixed {
        fn spec(&self) -> ToolSpec {
            spec(&self.0)
        }

        async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
            Ok(ToolOutput::text(format!("{}-out", self.0)))
        }
    }

    fn origin() -> Origin {
        Origin {
            agent: "root".into(),
            file: "agent/instructions.md".into(),
        }
    }

    fn group(name: &str, members: &[&str]) -> Group {
        Group::new(
            name,
            format!("what {name} is for"),
            members.iter().map(|m| (*m).to_owned()).collect(),
        )
    }

    #[test]
    fn a_group_whose_members_are_all_given_has_a_loader() {
        let groups = Groups::bind(
            &origin(),
            vec![group("bash", &["run_command", "read_file"])],
            &given(&["run_command", "read_file"]),
        )
        .unwrap();
        assert_eq!(
            groups.declared_loaders(),
            [Loader {
                name: "load__group__bash".into(),
                holds: vec!["run_command".into(), "read_file".into()],
                note: "what bash is for".into(),
                note_is_server: false,
            }]
        );
        assert_eq!(groups.loader_tools().len(), 1);
    }

    /// A group withholds its members until it is loaded and announces a loader: it declares both,
    /// because a session's set is what the run can be offered, not what one turn offers (ADR 0054
    /// decision 4).
    #[test]
    fn the_groups_declare_their_loaders_and_members() {
        let groups = Groups::bind(
            &origin(),
            vec![group("bash", &["run_command", "read_file"])],
            &given(&["run_command", "read_file"]),
        )
        .unwrap();
        assert_eq!(
            groups.declared(),
            Declared::All(vec![
                "load__group__bash".to_owned(),
                "run_command".to_owned(),
                "read_file".to_owned(),
            ])
        );
    }

    #[test]
    fn a_member_the_agent_was_not_given_is_dropped_and_an_empty_group_has_no_loader() {
        let groups = Groups::bind(
            &origin(),
            vec![group("bash", &["run_command", "write_file"])],
            &given(&["run_command"]),
        )
        .unwrap();
        assert_eq!(groups.declared_loaders()[0].holds, ["run_command"]);
        let empty = Groups::bind(
            &origin(),
            vec![group("repo", &["write_file"])],
            &given(&["run_command"]),
        )
        .unwrap();
        assert!(empty.declared_loaders().is_empty());
        assert!(empty.loader_tools().is_empty());
    }

    #[test]
    fn a_searchable_group_is_refused_until_s2() {
        let error = Groups::bind(
            &origin(),
            vec![group("mine", &["a"]).searchable()],
            &given(&["a"]),
        )
        .unwrap_err();
        assert!(matches!(error, Error::SearchableGroup { .. }), "{error}");
        let text = error.to_string();
        assert!(
            text.contains("cannot bind a searchable group until S2"),
            "{text}"
        );
    }

    #[test]
    fn a_group_name_that_does_not_fit_is_refused() {
        for bad in ["", "Bash", "a__b", "a_", "_a", "a-b", &"a".repeat(41)] {
            let error =
                Groups::bind(&origin(), vec![group(bad, &["a"])], &given(&["a"])).unwrap_err();
            assert!(matches!(error, Error::GroupName { .. }), "{bad}: {error}");
        }
        for good in ["bash", "a", "a_b", "a1_b2"] {
            assert!(name_fits(good), "{good}");
        }
    }

    #[test]
    fn a_registered_tool_named_after_a_loader_is_refused() {
        let error = Groups::bind(
            &origin(),
            vec![group("bash", &["run_command"])],
            &given(&["run_command", "load__group__bash"]),
        )
        .unwrap_err();
        assert!(
            matches!(error, Error::ReservedLoaderName { ref tool, .. } if tool == "load__group__bash"),
            "{error}"
        );
    }

    #[test]
    fn the_keywords_are_bounded_like_a_when() {
        assert!(keywords_fit(&["linear".into()]));
        assert!(!keywords_fit(&[]));
        assert!(!keywords_fit(&vec!["k".into(); MAX_KEYWORDS + 1]));
        assert!(!keywords_fit(&["x".repeat(MAX_KEYWORD_CHARS + 1)]));
        assert!(keywords_fit(&["x".repeat(MAX_KEYWORD_CHARS)]));
        assert!(!keywords_fit(&["a\nb".into()]));
    }

    /// The refusal names at most eight keywords and says how many more, as `when`'s did.
    #[test]
    fn a_keyword_refusal_lists_at_most_eight_and_says_how_many_more() {
        let keywords: Vec<String> = (0..16).map(|n| format!("k{n}")).collect();
        let group = group("x", &["x__t"]).with_keywords(keywords);
        let text = reason(&group, "x__t");
        assert!(
            text.contains("k0, k1, k2, k3, k4, k5, k6, k7 and 8 more"),
            "{text}"
        );
        assert!(
            !text.contains("k8"),
            "the ninth is counted, not named: {text}"
        );
    }

    #[test]
    fn the_short_note_ends_with_an_ellipsis_when_cut() {
        let note = short_note(&"x".repeat(300));
        assert!(note.ends_with('…'), "{note}");
        assert!(note.len() <= SHORT_NOTE_MAX_BYTES, "{}", note.len());
        assert!(note.len() > SHORT_NOTE_MAX_BYTES - 10, "{}", note.len());
        // A Unicode line separator is flattened like a newline.
        let note = short_note("a\u{2028}b\u{2029}c");
        assert_eq!(note, "a b c");
    }

    /// A seeded old state's loader is the group's, so its tools are offered and a call is not
    /// refused.
    #[tokio::test]
    async fn a_seeded_loaded_set_offers_the_groups_tools() {
        let groups = Groups::bind(
            &origin(),
            vec![group("docs", &["docs__search"])],
            &given(&["docs__search"]),
        )
        .unwrap();
        let seeded = vec![Loaded {
            loader: "load__group__docs".into(),
            tools: Vec::new(),
            note: String::new(),
            note_is_server: true,
        }];
        let ctx = ctx(Some("a typo"), seeded);
        assert!(
            groups.withhold(&ctx, &["docs__search"]).await.is_empty(),
            "the seeded loader is the group's: the tool is not withheld"
        );
        assert_eq!(
            groups.appended(&ctx).await[0].name,
            "docs__search",
            "and the tool is offered"
        );
    }

    #[test]
    fn the_short_note_is_one_line_of_at_most_two_hundred_bytes() {
        let long = format!("a\nb {}", "x".repeat(300));
        let note = short_note(&long);
        assert!(!note.contains('\n'), "{note}");
        assert!(note.len() <= SHORT_NOTE_MAX_BYTES, "{}", note.len());
    }

    #[test]
    fn the_task_loads_a_group_by_its_keywords() {
        let group = group("linear", &["linear__x"]).with_keywords(vec!["linear".into()]);
        assert!(group.matches(Some("fix the LINEAR ticket")));
        assert!(!group.matches(Some("a typo")));
        assert!(!group.matches(None));
    }

    fn ctx(task: Option<&str>, loaded: Vec<Loaded>) -> SourceCtx {
        SourceCtx::detached(serde_json::Map::new())
            .with_task(task)
            .with_loaded(loaded)
    }

    #[tokio::test]
    async fn an_unloaded_group_is_withheld_and_a_loaded_one_is_appended() {
        let groups = Groups::bind(
            &origin(),
            vec![
                group("bash", &["run_command", "read_file"]),
                group("repo", &["write_file"]),
            ],
            &given(&["run_command", "read_file", "write_file"]),
        )
        .unwrap();
        let held = groups
            .withhold(
                &ctx(Some("a typo"), Vec::new()),
                &["run_command", "read_file", "write_file"],
            )
            .await;
        assert_eq!(
            held.iter().map(|h| h.tool.as_str()).collect::<Vec<_>>(),
            ["run_command", "read_file", "write_file"]
        );
        assert!(
            held[0].reason.contains("load__group__bash"),
            "{}",
            held[0].reason
        );
        assert!(
            groups
                .appended(&ctx(Some("a typo"), Vec::new()))
                .await
                .is_empty()
        );
        let loaded = vec![Loaded {
            loader: "load__group__bash".into(),
            tools: vec!["run_command".into(), "read_file".into()],
            note: "what bash is for".into(),
            note_is_server: false,
        }];
        assert!(
            groups
                .withhold(
                    &ctx(Some("a typo"), loaded.clone()),
                    &["run_command", "read_file"]
                )
                .await
                .is_empty()
        );
        let appended = groups.appended(&ctx(Some("a typo"), loaded)).await;
        assert_eq!(
            appended.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["run_command", "read_file"]
        );
    }

    #[tokio::test]
    async fn a_task_that_holds_a_keyword_keeps_the_groups_tools_in_place() {
        let groups = Groups::bind(
            &origin(),
            vec![group("linear", &["linear__x"]).with_keywords(vec!["linear".into()])],
            &given(&["linear__x"]),
        )
        .unwrap();
        // The group is loaded from the first request, so its tool is not withheld and stands where
        // the agent's own list puts it: it is not appended, and no turn records a growth.
        assert!(
            groups
                .withhold(&ctx(Some("the linear ticket"), Vec::new()), &["linear__x"])
                .await
                .is_empty()
        );
        assert!(
            groups
                .appended(&ctx(Some("the linear ticket"), Vec::new()))
                .await
                .is_empty(),
            "a task-loaded group is not appended: its tools were never withheld"
        );
        // The loader of a group the task loaded is not "still available".
        assert!(
            groups
                .loaders(&ctx(Some("the linear ticket"), Vec::new()))
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_removed_tool_is_withheld_and_not_appended() {
        let groups = Groups::bind(
            &origin(),
            vec![group("bash", &["run_command"])],
            &given(&["run_command"]),
        )
        .unwrap();
        let loaded = vec![Loaded {
            loader: "load__group__bash".into(),
            tools: vec!["run_command".into()],
            note: String::new(),
            note_is_server: false,
        }];
        let ctx = ctx(Some("a typo"), loaded).with_removed_tools(vec!["run_command".to_owned()]);
        let held = groups.withhold(&ctx, &["run_command"]).await;
        assert_eq!(held.len(), 1);
        assert!(
            held[0].reason.contains("not available"),
            "{}",
            held[0].reason
        );
        assert!(groups.appended(&ctx).await.is_empty());
    }

    #[tokio::test]
    async fn a_loader_loads_its_group_once_and_says_what_arrived() {
        let groups = Groups::bind(
            &origin(),
            vec![group("bash", &["run_command", "read_file"])],
            &given(&["run_command", "read_file"]),
        )
        .unwrap();
        let loader = groups.loader_tools().pop().unwrap().1;
        let tool_ctx =
            ToolCtx::detached("load__group__bash", "c1", Arc::new(adam_runtime::NoopSink));
        let out = loader.call(&tool_ctx, json!({})).await.unwrap();
        assert!(!out.is_error, "{}", out.content);
        assert!(
            out.content.contains("run_command, read_file"),
            "{}",
            out.content
        );
        assert!(out.content.contains("what bash is for"), "{}", out.content);
        assert!(out.content.contains("re-reads"), "{}", out.content);
        assert_eq!(out.loaded.len(), 1);
        assert_eq!(out.loaded[0].loader, "load__group__bash");
        assert_eq!(out.loaded[0].note, "what bash is for");

        let again = ToolCtx::detached("load__group__bash", "c2", Arc::new(adam_runtime::NoopSink))
            .with_loaded(out.loaded.clone());
        let refused = loader.call(&again, json!({})).await.unwrap();
        assert!(refused.is_error);
        assert!(
            refused.content.contains("already loaded"),
            "{}",
            refused.content
        );
        assert!(refused.loaded.is_empty());
    }

    #[tokio::test]
    async fn a_loader_for_a_group_the_task_loaded_is_refused() {
        let groups = Groups::bind(
            &origin(),
            vec![group("linear", &["linear__x"]).with_keywords(vec!["linear".into()])],
            &given(&["linear__x"]),
        )
        .unwrap();
        let loader = groups.loader_tools().pop().unwrap().1;
        let ctx = ToolCtx::detached(
            "load__group__linear",
            "c1",
            Arc::new(adam_runtime::NoopSink),
        )
        .with_task(Some(Arc::from("the linear ticket")));
        let out = loader.call(&ctx, json!({})).await.unwrap();
        assert!(out.is_error);
        assert!(out.content.contains("the task mentions"), "{}", out.content);
    }

    /// The search reads `*` like `tools:` does.
    #[test]
    fn a_pattern_matches_by_its_star() {
        assert!(glob_matches("github__*", "github__search"));
        assert!(glob_matches("*__search", "github__search"));
        assert!(glob_matches("a*c*e", "abcde"));
        assert!(glob_matches("read_file", "read_file"));
        assert!(!glob_matches("github__*", "linear__search"));
        assert!(!glob_matches("read_file", "read_files"));
        assert!(!glob_matches("a*b", "a"));
    }

    fn five_groups() -> Vec<Arc<Groups>> {
        let names = ["tool1", "tool2", "tool3", "tool4", "tool5"];
        let defs: Vec<Group> = names
            .iter()
            .enumerate()
            .map(|(i, name)| group(&format!("g{}", i + 1), &[name]))
            .collect();
        vec![Arc::new(
            Groups::bind(&origin(), defs, &given(&names)).unwrap(),
        )]
    }

    fn detached() -> ToolCtx {
        ToolCtx::detached("find_tools", "c1", Arc::new(adam_runtime::NoopSink))
    }

    /// One call loads at most three groups, however many match, and says which.
    #[tokio::test]
    async fn one_find_loads_at_most_three_groups() {
        let find = FindTools::new(five_groups()).unwrap();
        let out = find
            .call(&detached(), json!({"query": "tool"}))
            .await
            .unwrap();
        let text = out.content.clone();
        assert_eq!(text.matches("\n`g").count(), MAX_FIND_GROUPS, "{text}");
        let one = find
            .call(&detached(), json!({"query": "tool", "limit": 1}))
            .await
            .unwrap();
        assert_eq!(one.content.matches("\n`g").count(), 1, "{}", one.content);
    }

    /// A tool the session leaves out or denies is neither loaded nor named.
    #[tokio::test]
    async fn a_find_neither_names_nor_loads_what_the_session_denies() {
        let find = FindTools::new(five_groups()).unwrap();
        let mut context = serde_json::Map::new();
        context.insert(
            adam_llm_agent::SESSION_TOOLS_CONTEXT_KEY.to_owned(),
            json!({"denyTools": ["tool1", "tool2", "tool3", "tool4"]}),
        );
        let ctx = detached().with_context(context);
        let out = find.call(&ctx, json!({"query": "tool"})).await.unwrap();
        assert!(
            out.content.contains("`g5`") && !out.content.contains("tool1"),
            "{}",
            out.content
        );
        assert_eq!(out.content.matches("\n`g").count(), 1, "{}", out.content);
    }
}
