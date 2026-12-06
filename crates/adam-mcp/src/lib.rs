//! The servers of an `mcp.json`, as tools an [`LlmAgent`](adam_llm_agent::LlmAgent) can call.
//!
//! [`McpServers::connect`] takes the [`McpConfig`](adam_agent_fs::McpConfig) that `adam-agent-fs`
//! parsed, an [`Env`] (values for `${VAR}`, before its source, the process environment by default) and an [`McpPolicy`] (what
//! the deployment allows), connects to every server over streamable HTTP or, when the policy allows a
//! local process, stdio, lists their tools, and [`McpServers::tools`] gives them back as tools named
//! `<server>__<tool>`. Everything that can be wrong is an [`Error`] at startup, naming the server and
//! never a value that came from a variable.
//!
//! A call is one MCP `tools/call`. Every failure of it is an error *result* for the model, never a
//! `ToolError::Transient`: MCP has no idempotency key, so the call may or may not have run and retrying
//! it is not this crate's decision. Inside an `LlmAgent` the call is a journaled step, so a replay of a
//! committed call does not repeat it, and a transition that fails before it commits does (at-least-once).
//! A deployment can give a server a bearer token **per call** ([`McpPolicy::bearer_per_call`],
//! [`CallBearer`]), for a server that serves many accounts with one process; its calls then each
//! get a connection of their own, and the one `ToolError::Transient` there is comes from the
//! deployment's bearer, before anything is sent.
//! `adam-assembly` (feature `mcp`) wires this into each agent; the README has the diagrams, the
//! security notes and the facts about the SDK.
#![warn(missing_docs)]

mod bearer;
mod connection;
mod error;
mod expand;
mod file_uploads;
mod once;
mod policy;
mod prompts;
mod redact;
mod roots;
mod servers;
mod sign;
mod text;
mod tool;
mod upload;
mod url;

pub use error::{Error, UrlProblem, VarProblem};
pub use expand::Env;
pub use file_uploads::{DynFileUploads, FileUploads, send_by_reference};
pub use once::{CallOptions, Endpoint, EndpointError, RemoteResult, RemoteTool};
pub use policy::{
    CallBearer, DEFAULT_CALL_TIMEOUT, DEFAULT_CONNECT_TIMEOUT, DEFAULT_MAX_CALL,
    DEFAULT_RESULT_BYTES, DEFAULT_THREAD_TOOLS_MAX_CALL, MIN_RESULT_BYTES, McpPolicy,
};
pub use prompts::{PromptCommand, PromptError};
pub use roots::{ExtraRoots, MAX_CA_FILE_BYTES, RootsError};
pub use servers::{MAX_INSTRUCTIONS_BYTES, MAX_SERVER_INSTRUCTIONS_BYTES, McpServers};
pub use sign::{RequestSigner, SIGNATURE_HEADER, SignError, SigningInput};
#[allow(deprecated)] // the old name, kept for the consumers that still read it
pub use text::MAX_RESULT_BYTES;
pub use upload::{
    DEFAULT_PUT_TIMEOUT, REQUEST_UPLOAD, UploadError, UploadRequest, UploadSlot, Uploaded, Uploader,
};
