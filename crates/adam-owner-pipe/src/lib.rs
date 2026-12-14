#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

mod name;
mod owner;
mod sddl;
#[cfg(windows)]
mod windows;

pub use name::{NameError, PIPE_PREFIX, validate_name};
pub use owner::{ExpectedOwner, WrongServer};
pub use sddl::{SidError, owner_only_directory_sddl, owner_only_sddl};
#[cfg(windows)]
pub use windows::{OwnerOnly, make_directory_private, open_client};
