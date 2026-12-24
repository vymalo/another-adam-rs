//! Which tools of a served agent wait for the person's yes (`APPROVAL_TOOLS`, `approvals/v1`): the
//! names as the deployment wrote them, and the compiled plugin that asks.

use std::sync::Arc;

use adam::Assembly;
use adam_llm_agent::{Decision, HookResult, HookedCall, Plugin};

/// The variable that names the tools whose calls wait for the person's yes.
pub const APPROVAL_TOOLS_ENV: &str = "APPROVAL_TOOLS";

/// How long a call waits for the person's yes. Past it the call is refused and the run goes on.
pub const APPROVAL_LIMIT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The plugin's registered name.
const NAME: &str = "approval-tools";

/// The words the person reads above the call.
const QUESTION: &str = "This agent asks before it uses this tool.";

/// What separates a server's name from its tool's in the name the model calls.
const SERVER: &str = "__";

/// One entry: a tool's exact name, or `server__prefix*`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Tool(String),
    /// The text before the `*`; it holds the whole `server__`.
    Prefix(String),
}

impl Entry {
    fn parse(word: &str) -> Option<Self> {
        let (name, prefix) = match word.strip_suffix('*') {
            Some(name) => (name, true),
            None => (word, false),
        };
        let plain = !name.is_empty()
            && !name.contains(|c: char| c == '*' || c.is_whitespace() || c.is_control());
        if !plain {
            return None;
        }
        if !prefix {
            return Some(Self::Tool(name.to_owned()));
        }
        // A pattern stays inside one server: a bare `*` would hold the agent's own `questions` too.
        server_of(name).map(|_| Self::Prefix(name.to_owned()))
    }

    fn matches(&self, tool: &str) -> bool {
        match self {
            Self::Tool(name) => name == tool,
            Self::Prefix(prefix) => tool.starts_with(prefix.as_str()),
        }
    }

    /// The name of the entry's server, `None` for one of the agent's own tools.
    fn server(&self) -> Option<&str> {
        match self {
            Self::Tool(name) | Self::Prefix(name) => server_of(name),
        }
    }
}

impl std::fmt::Display for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tool(name) => f.write_str(name),
            Self::Prefix(prefix) => write!(f, "{prefix}*"),
        }
    }
}

fn server_of(name: &str) -> Option<&str> {
    name.split_once(SERVER)
        .map(|(server, _)| server)
        .filter(|server| !server.is_empty())
}

/// The tools whose calls wait for the person's yes. Empty, the default, asks about nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovalTools(Vec<Entry>);

impl ApprovalTools {
    /// Reads `APPROVAL_TOOLS`: comma-separated names, or `server__prefix*` for the tools of one MCP
    /// server. An entry of another shape is added to `problems`.
    pub fn parse(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let raw = get(APPROVAL_TOOLS_ENV).unwrap_or_default();
        let mut entries = Vec::new();
        for word in raw.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            match Entry::parse(word) {
                Some(entry) if entries.contains(&entry) => {}
                Some(entry) => entries.push(entry),
                None => problems.push(format!(
                    "{APPROVAL_TOOLS_ENV} {word:?} is neither a tool's name nor `server__*` (a `*` \
                     only at the end, after the server's name and `__`)"
                )),
            }
        }
        Self(entries)
    }

    /// Whether no tool asks.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn asks(&self, tool: &str) -> bool {
        self.0.iter().any(|entry| entry.matches(tool))
    }

    pub(crate) fn plugin(self) -> Arc<dyn Plugin> {
        Arc::new(AsksFirst(self))
    }

    /// Checks each entry against the tools of `assembly` and `others`, the names its conversation's
    /// endpoint may add. An entry that holds nothing back must not look as if it did: one for the
    /// agent's own tools, or for a server connected here, is an error. One for a server that is not
    /// connected here is only logged, because a person may attach that server later.
    pub(crate) fn check(&self, assembly: &Assembly, others: &[String]) -> Result<(), String> {
        let tools: Vec<&str> = assembly
            .info()
            .iter()
            .flat_map(|agent| agent.tools.iter())
            .chain(others)
            .map(String::as_str)
            .collect();
        for entry in &self.0 {
            if tools.iter().any(|tool| entry.matches(tool)) {
                continue;
            }
            match entry.server() {
                Some(server) if !tools.iter().any(|t| server_of(t) == Some(server)) => {
                    tracing::warn!(
                        entry = %entry,
                        "APPROVAL_TOOLS names a server this agent does not connect: it asks only if a conversation attaches one of that name"
                    );
                }
                _ => return Err(entry.to_string()),
            }
        }
        Ok(())
    }
}

/// Asks the person before each call of the tools it holds.
struct AsksFirst(ApprovalTools);

impl Plugin for AsksFirst {
    fn name(&self) -> &str {
        NAME
    }

    fn asks_about(&self, tool: &str) -> bool {
        self.0.asks(tool)
    }

    fn before_tool(&self, call: &mut HookedCall<'_>) -> HookResult {
        Ok(if self.0.asks(call.tool) {
            Decision::Ask(QUESTION.to_owned())
        } else {
            Decision::Continue
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str) -> (ApprovalTools, Vec<String>) {
        let mut problems = Vec::new();
        let tools = ApprovalTools::parse(&|_: &str| Some(raw.to_owned()), &mut problems);
        (tools, problems)
    }

    #[test]
    fn unset_asks_about_nothing() {
        let mut problems = Vec::new();
        let tools = ApprovalTools::parse(&|_: &str| None, &mut problems);
        assert!(tools.is_empty() && problems.is_empty());
        assert!(!tools.asks("crm__send"));
    }

    #[test]
    fn a_name_is_exact_and_a_pattern_stays_inside_its_server() {
        let (tools, problems) = read(" share_text , crm__*, mail__send_*,crm__* ,");
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(tools.0.len(), 3, "a repeat is one entry");
        for held in ["share_text", "crm__send", "crm__list", "mail__send_draft"] {
            assert!(tools.asks(held), "{held}");
        }
        for free in [
            "share_text2",
            "crm2__send",
            "crm",
            "mail__list",
            "questions",
        ] {
            assert!(!tools.asks(free), "{free}");
        }
    }

    #[test]
    fn an_entry_of_another_shape_is_a_problem_that_names_it() {
        for bad in ["*", "send*", "__*", "*__send", "crm__*_x", "a b"] {
            let (tools, problems) = read(&format!("ok,{bad}"));
            assert_eq!(problems.len(), 1, "{bad}");
            assert!(problems[0].contains(&format!("{bad:?}")), "{problems:?}");
            assert!(tools.asks("ok"));
        }
    }
}
