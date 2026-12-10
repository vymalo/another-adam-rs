//! [`McpSettings`]: the MCP and thread-tools settings.

use super::*;

/// The default of `THREAD_TOOLS_MAX_CALL_SECS`: one hour.
pub const DEFAULT_THREAD_TOOLS_MAX_CALL_SECS: u64 = 3600;

/// The default of `MCP_MAX_CALL_SECS`: fifteen minutes.
pub const DEFAULT_MCP_MAX_CALL_SECS: u64 = 900;

/// The most `MCP_MAX_CALL_SECS` may say: a day.
pub const MAX_MCP_MAX_CALL_SECS: u64 = 86_400;

/// The most `THREAD_TOOLS_MAX_CALL_SECS` may say: a day.
pub const MAX_THREAD_TOOLS_MAX_CALL_SECS: u64 = 86_400;

/// What the deployment lets an agent folder's `mcp.json` do (`MCP_ALLOW_STDIO`,
/// `MCP_ALLOW_INSECURE`, `MCP_ALLOW_URL_VARS`), and how long it waits for the thread's tools
/// (`THREAD_TOOLS_MAX_CALL_SECS`). The files say which servers an agent uses; these say which kinds
/// may be used. Every flag is off by default, as in [`McpPolicy`](adam_mcp::McpPolicy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSettings {
    /// `MCP_ALLOW_STDIO`: a server may be a local process (`command` in `mcp.json`). The file
    /// would decide what this process runs, with this process's rights.
    pub allow_stdio: bool,
    /// `MCP_ALLOW_INSECURE`: a server may be at a plain `http` URL that is not this machine.
    /// Development only: the requests and their headers cross the network in the clear.
    pub allow_insecure: bool,
    /// `MCP_ALLOW_URL_VARS`: a server's `url` may contain `${VAR}`. Off by default because the
    /// MCP client library logs the URL it dials; a credential belongs in `headers`, which are
    /// never logged, and `${VAR}` in a header works without this flag.
    pub allow_url_vars: bool,
    /// `THREAD_TOOLS_MAX_CALL_SECS`: the longest, in seconds, that a call to a tool of the thread's
    /// tools endpoint is waited for. A tool of the orchestration layer says how long it may take
    /// (`_meta["thread-tools/v1"].timeoutSecs`: 125 s for a relayed search, 30 minutes for an
    /// asked agent); the agent waits that long, **capped by this**. 1 to 86400, default 3600.
    pub thread_tools_max_call_secs: u64,
    /// `MCP_MAX_CALL_SECS`: the longest, in seconds, that an agent's own files may ask of one MCP
    /// server: a `timeoutSecs` or a `connectTimeoutSecs` of an `mcp.json` (or of the extra MCP
    /// file) above it is lowered to it, with a warning at startup. The files never decide alone
    /// how long a call may take. 1 to 86400, default 900.
    pub max_call_secs: u64,
    /// `MCP_CA_FILE`: certificates trusted for the MCP servers and the thread-tools endpoint beside
    /// the default roots, read from the PEM file the variable names (`None` when unset). For a
    /// server in the cluster whose certificate a private CA signed: with its CA here it is reached
    /// over `https`, with no need for `MCP_ALLOW_INSECURE`. Not for the model endpoint
    /// (`MODEL_CA_FILE`).
    pub ca_roots: Option<adam_mcp::ExtraRoots>,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            allow_stdio: false,
            allow_insecure: false,
            allow_url_vars: false,
            thread_tools_max_call_secs: DEFAULT_THREAD_TOOLS_MAX_CALL_SECS,
            max_call_secs: DEFAULT_MCP_MAX_CALL_SECS,
            ca_roots: None,
        }
    }
}

impl McpSettings {
    /// Read the three flags (`true`/`1`, `false`/`0`), adding a problem for a value that is
    /// neither, and the cap on a call to the thread's tools (a whole number of seconds from 1 to
    /// 86400, else a problem and the default).
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        Self {
            allow_stdio: parse_flag(&get, "MCP_ALLOW_STDIO", problems),
            allow_insecure: parse_flag(&get, "MCP_ALLOW_INSECURE", problems),
            allow_url_vars: parse_flag(&get, "MCP_ALLOW_URL_VARS", problems),
            thread_tools_max_call_secs: parse_max_call_secs(&get, problems),
            max_call_secs: parse_mcp_max_call_secs(&get, problems),
            ca_roots: parse_mcp_ca_file(&get, problems),
        }
    }

    /// The policy `AgentDef::connect_mcp` is given.
    pub fn policy(&self) -> adam_mcp::McpPolicy {
        adam_mcp::McpPolicy::default()
            .trust_roots(self.ca_roots.clone().unwrap_or_default())
            .allow_stdio(self.allow_stdio)
            .allow_insecure(self.allow_insecure)
            .allow_url_secrets(self.allow_url_vars)
            .thread_tools_max_call(std::time::Duration::from_secs(
                self.thread_tools_max_call_secs,
            ))
            .max_call(std::time::Duration::from_secs(self.max_call_secs))
    }
}

/// `MCP_CA_FILE`: the certificates of the PEM file it names, `None` when unset or blank. A file that
/// cannot be read, is not PEM or holds no certificate the TLS backend accepts is a problem.
pub(super) fn parse_mcp_ca_file(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<adam_mcp::ExtraRoots> {
    let raw = get("MCP_CA_FILE")?;
    let path = std::path::PathBuf::from(raw.trim());
    match adam_mcp::ExtraRoots::read(&path) {
        Ok(roots) => Some(roots),
        Err(e) => {
            problems.push(format!("MCP_CA_FILE {:?}: {e}", path.display().to_string()));
            None
        }
    }
}

/// `MCP_MAX_CALL_SECS`: 1 to 86400, [`DEFAULT_MCP_MAX_CALL_SECS`] when unset or blank; anything
/// else is a problem and the default.
pub(super) fn parse_mcp_max_call_secs(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> u64 {
    const NAME: &str = "MCP_MAX_CALL_SECS";
    let secs = parse_or(get, NAME, DEFAULT_MCP_MAX_CALL_SECS, problems);
    if (1..=MAX_MCP_MAX_CALL_SECS).contains(&secs) {
        return secs;
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MAX_MCP_MAX_CALL_SECS} seconds, got {secs}"
    ));
    DEFAULT_MCP_MAX_CALL_SECS
}

/// `THREAD_TOOLS_MAX_CALL_SECS`: 1 to 86400, [`DEFAULT_THREAD_TOOLS_MAX_CALL_SECS`] when unset or
/// blank; anything else is a problem and the default.
pub(super) fn parse_max_call_secs(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> u64 {
    const NAME: &str = "THREAD_TOOLS_MAX_CALL_SECS";
    let secs = parse_or(get, NAME, DEFAULT_THREAD_TOOLS_MAX_CALL_SECS, problems);
    if (1..=MAX_THREAD_TOOLS_MAX_CALL_SECS).contains(&secs) {
        return secs;
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MAX_THREAD_TOOLS_MAX_CALL_SECS} seconds, got {secs}"
    ));
    DEFAULT_THREAD_TOOLS_MAX_CALL_SECS
}
