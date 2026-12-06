//! The A2A methods as CrateStack procedures (ADR 0108): the schema `schema/a2a.cstack`, its generated server (feature
//! `server`) and its generated client (feature `client`).

#[cfg(feature = "client")]
pub mod client;
#[cfg(any(feature = "signed", feature = "client"))]
pub mod convert;
#[cfg(feature = "signed")]
pub mod server;
