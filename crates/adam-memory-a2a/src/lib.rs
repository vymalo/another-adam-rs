//! The delegating promotion pass of adam-rs (ADR 0096 decision 5, slice P3).
//!
//! [`A2aPass`] is a [`PromotionPass`](adam_memory::PromotionPass) whose judge is another A2A agent:
//! it submits L1's evidence and finds the candidates itself, sends the candidates as one task, and
//! applies the delegate's verdicts after validating the whole answer. See [`wire`] for the
//! extension `https://agents.vymalo.com/a2a/extensions/promotion/v1`.
//!
//! * **Fail closed.** A [`Delegate`] cannot be built without an `https` (or loopback) URL and a
//!   token; a delegate whose card lacks the extension is sent nothing; a delegate that is down, slow,
//!   or answers badly makes the pass fail with a class, writes nothing and moves no watermark.
//! * **The request holds no key and no id**: no L1 key, no run, conversation or caller id, no token.
//! * **The delegate chooses among candidates the local rule made.** It may suggest the lesson's
//!   text, which is checked like any lesson before anything is written.

#![warn(missing_docs)]

mod build;
mod delegate;
mod pass;
pub mod wire;

pub use build::{BuildError, PassOver, PassParts, build_pass};
pub use delegate::{ConfigError, Delegate, DelegateError};
pub use pass::{A2aPass, SUGGESTION_REFUSED};
pub use wire::PROMOTION_EXTENSION;
