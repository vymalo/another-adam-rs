//! The A2A methods as CrateStack procedures (ADR 0108): the schema `schema/a2a.cstack`, its generated server (feature
//! `server`) and its generated client (feature `client`).

#[cfg(feature = "client")]
pub mod client;
pub mod convert;
#[cfg(feature = "server")]
pub mod server;
