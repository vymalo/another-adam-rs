#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

mod name;
mod sddl;
#[cfg(windows)]
mod windows;

pub use name::{NameError, PIPE_PREFIX, validate_name};
pub use sddl::{SidError, owner_only_sddl};
#[cfg(windows)]
pub use windows::OwnerOnly;
