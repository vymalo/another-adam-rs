#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{Accounting, Job, Limits, MAX_CPU_RATE, TICKS_PER_SECOND};
