#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

mod component;
mod error;
#[cfg(windows)]
mod windows;

pub use component::check_component;
pub use error::{ComponentError, OpenError};
#[cfg(windows)]
pub use windows::{
    Dir, Entry, FileId, FileMode, VolumeSpace, allocated_size, attributes_of, file_id, file_id_at,
    volume_space,
};
