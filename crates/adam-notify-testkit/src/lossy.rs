//! [`LossyNotifier`]: a [`Notifier`] wrapper that drops, delays and duplicates signals on demand
//! (ADR 0095, T3).
//!
//! A signal is a hint, never the truth (Rule 5): the store and the polling loop decide, and a
//! notifier only makes workers answer sooner. This wrapper is how a test proves it. Put it between
//! a runtime and a real notifier, set a [`Fault`], and the runs must still complete, once, with
//! the right answer; a test also checks the fault bit (`dropped`, `duplicated`, `delayed`), so a
//! wrapper that did nothing cannot pass.
//!
//! ```
//! # tokio_test_block(async {
//! use adam_notify_testkit::{Fault, LossyNotifier};
//! use adam_core::RunId;
//! use adam_runtime::{LocalNotifier, Notifier, Signal};
//!
//! let lossy = LossyNotifier::new(LocalNotifier::default());
//! lossy.set(Fault::DropAll);
//! lossy.publish(Signal::Finished { run: RunId::new() }).await;
//! assert_eq!((lossy.published(), lossy.dropped()), (1, 1));
//! # });
//! # fn tokio_test_block(f: impl std::future::Future<Output = ()>) {
//! #     tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(f)
//! # }
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use adam_runtime::{Delivery, DynNotifier, Notifier, Signal};
use async_trait::async_trait;
use futures::stream::BoxStream;

/// What the wrapper does to the signals published through it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Every signal passes, in order: the wrapper is transparent.
    None,
    /// Every signal is dropped: a notifier whose transport is down.
    DropAll,
    /// About `per_mille` of 1000 signals are dropped, chosen by the seed and the signal's number:
    /// the same seed drops the same signals.
    Drop {
        /// Signals dropped per thousand published (1000 drops all).
        per_mille: u16,
        /// Makes the choice reproducible.
        seed: u64,
    },
    /// Every signal is published this many times, back to back: a transport that redelivers.
    Duplicate(u32),
    /// Every signal is published after this long, in a task of its own, so the publisher returns
    /// at once and signals can overtake one another when their delays differ.
    Delay(Duration),
}

struct Inner {
    inner: DynNotifier,
    fault: fault_word::Fault,
    published: AtomicU64,
    dropped: AtomicU64,
    duplicated: AtomicU64,
    delayed: AtomicU64,
}

/// A [`Notifier`] that forwards to another through a [`Fault`]. Clones share the fault and the
/// counters, so a test keeps one handle to change the fault while the runtimes hold others.
#[derive(Clone)]
pub struct LossyNotifier {
    shared: Arc<Inner>,
}

impl std::fmt::Debug for LossyNotifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LossyNotifier")
            .field("fault", &self.fault())
            .field("published", &self.published())
            .finish_non_exhaustive()
    }
}

/// The fault, kept in atomics so that no lock guards it (ADR 0101).
mod fault_word {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    /// A [`super::Fault`] packed into two words: a tag with its small argument, and a big argument.
    pub(super) struct Fault {
        head: AtomicU64,
        tail: AtomicU64,
    }

    impl Fault {
        pub(super) const fn new() -> Self {
            Self {
                head: AtomicU64::new(0),
                tail: AtomicU64::new(0),
            }
        }

        pub(super) fn set(&self, fault: super::Fault) {
            let (head, tail) = match fault {
                super::Fault::None => (0, 0),
                super::Fault::DropAll => (1 << 32, 0),
                super::Fault::Drop { per_mille, seed } => ((2 << 32) | u64::from(per_mille), seed),
                super::Fault::Duplicate(n) => ((3 << 32) | u64::from(n), 0),
                super::Fault::Delay(d) => {
                    (4 << 32, u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
                }
            };
            self.tail.store(tail, Ordering::SeqCst);
            self.head.store(head, Ordering::SeqCst);
        }

        pub(super) fn get(&self) -> super::Fault {
            let head = self.head.load(Ordering::SeqCst);
            let tail = self.tail.load(Ordering::SeqCst);
            match head >> 32 {
                1 => super::Fault::DropAll,
                2 => super::Fault::Drop {
                    per_mille: u16::try_from(head & 0xFFFF).unwrap_or(1000),
                    seed: tail,
                },
                3 => super::Fault::Duplicate(u32::try_from(head & 0xFFFF_FFFF).unwrap_or(1)),
                4 => super::Fault::Delay(Duration::from_millis(tail)),
                _ => super::Fault::None,
            }
        }
    }
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl LossyNotifier {
    /// Wrap `inner`; no fault yet.
    pub fn new(inner: impl Notifier) -> Self {
        Self {
            shared: Arc::new(Inner {
                inner: Arc::new(inner),
                fault: fault_word::Fault::new(),
                published: AtomicU64::new(0),
                dropped: AtomicU64::new(0),
                duplicated: AtomicU64::new(0),
                delayed: AtomicU64::new(0),
            }),
        }
    }

    /// Change the fault, for every clone, from the next signal on.
    pub fn set(&self, fault: Fault) {
        self.shared.fault.set(fault);
    }

    /// The fault in force.
    pub fn fault(&self) -> Fault {
        self.shared.fault.get()
    }

    /// Signals handed to `publish`, faulted or not.
    pub fn published(&self) -> u64 {
        self.shared.published.load(Ordering::SeqCst)
    }

    /// Signals the fault dropped.
    pub fn dropped(&self) -> u64 {
        self.shared.dropped.load(Ordering::SeqCst)
    }

    /// Extra copies the fault published (a signal published three times counts two).
    pub fn duplicated(&self) -> u64 {
        self.shared.duplicated.load(Ordering::SeqCst)
    }

    /// Signals the fault held back before publishing them.
    pub fn delayed(&self) -> u64 {
        self.shared.delayed.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl Notifier for LossyNotifier {
    async fn publish(&self, signal: Signal) {
        let n = self.shared.published.fetch_add(1, Ordering::SeqCst);
        match self.shared.fault.get() {
            Fault::None => self.shared.inner.publish(signal).await,
            Fault::DropAll => {
                self.shared.dropped.fetch_add(1, Ordering::SeqCst);
            }
            Fault::Drop { per_mille, seed } => {
                if mix(seed ^ mix(n)) % 1000 < u64::from(per_mille) {
                    self.shared.dropped.fetch_add(1, Ordering::SeqCst);
                } else {
                    self.shared.inner.publish(signal).await;
                }
            }
            Fault::Duplicate(copies) => {
                let copies = copies.max(1);
                self.shared
                    .duplicated
                    .fetch_add(u64::from(copies - 1), Ordering::SeqCst);
                for _ in 0..copies {
                    self.shared.inner.publish(signal.clone()).await;
                }
            }
            Fault::Delay(by) => {
                self.shared.delayed.fetch_add(1, Ordering::SeqCst);
                let inner = self.shared.inner.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(by).await;
                    inner.publish(signal).await;
                });
            }
        }
    }

    fn subscribe(&self) -> BoxStream<'static, Delivery> {
        self.shared.inner.subscribe()
    }
}
