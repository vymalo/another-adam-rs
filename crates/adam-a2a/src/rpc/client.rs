//! The generated client of `schema/a2a.cstack` (ADR 0108).
//!
//! Build one with [`crate::signed::client`]: the calls are `POST /rpc/procedure.<name>` on the compact signed wire, signed by the
//! caller's own leaf ([`crate::signed::SigningTransport`]). The input of each procedure starts with the five members
//! every call carries (`caller`, `thread`, `iat`, `envelope`, `extensions`); see `docs/reference/a2a-server.md`.

#![allow(missing_docs, clippy::all, clippy::pedantic, clippy::nursery)]

/// The macro's output, kept in a module of its own so the schema's types do not mix with this crate's.
pub mod generated {
    cratestack::include_client_schema!("schema/a2a.cstack");
}

pub use generated::cratestack_schema as schema;
