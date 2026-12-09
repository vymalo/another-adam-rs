//! The language-server client of the adam-rs coder (ADR 0044 slice 17).
//!
//! A language server is a process that reads a whole project and keeps what it understood. This
//! crate starts one **per run, slot, language and project root**, keeps it between calls until it is
//! idle (or the run parks or ends, or the worker stops), speaks the protocol to it and maps what the
//! model says (a line and a symbol) to what the server wants (a line and a column). The three tools
//! the model sees, `file_diagnostics`, `find_definition` and `find_references`, are declared in
//! [`adam-coder`](../adam_coder/index.html), which owns the run, the workspace and the access tier;
//! this crate has no tool, no run and no A2A.
//!
//! | Module | Holds |
//! |---|---|
//! | [`table`] | the closed table of servers: which program serves which files, how it starts, what it is told; code, never a setting |
//! | [`rpc`] | JSON-RPC 2.0 over `Content-Length` frames, with every bound on what a server sends |
//! | [`position`] | line and symbol to column in the encoding the server agreed to, paths and `file://` URIs |
//! | [`server`] | the [`Servers`] registry, one [`Server`](server::Server) per key, its start, sync, readiness and stop points |
//! | [`ask`] | the limits of a call, the checks of the model's arguments, the project root of a file, the places a server names |
//!
//! # What a server may do
//!
//! The client never declares `workspace.applyEdit` and answers a server that asks anyway with
//! `applied: false`. A server has a [`Mode`]: **safe** (no build script, no procedural macro, no check
//! on save, the image's TypeScript with no plugin) or **full**. This crate does not decide which: the
//! caller does, and for a safe server it keeps a reference of the slot's state in the server
//! ([`Gate::remember_reference`](server::Gate::remember_reference)) and compares it after each call.
//! A server runs where `run_command` runs, as the same user, with the same variables hidden, and
//! everything it says is meant to pass through the [`Redactor`](adam_code_tools::redact::Redactor).
//!
//! # What it takes from the coder, and how
//!
//! Nothing: the dependency points down. The shell, the process pool and the confined read are
//! [`adam_code_tools`]; the state a caller compares after a call is a value of the caller's own type
//! that the server stores as `dyn Any`.

pub mod ask;
pub mod position;
pub mod rpc;
pub mod server;
pub mod table;

pub use server::{Probe, ServerInfo, Servers};
pub use table::{Language, Mode, ServerSpec, ServerTable, Settings};
