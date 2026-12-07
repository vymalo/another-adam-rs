//! The receiver's table of the messages it already committed.
//!
//! A send may reach the receiver twice (the router tries each applicable route in turn), and
//! `Runtime::deliver` does not deduplicate, so the receiver's adapter drops a message whose
//! `(from, id)` it has already admitted. The entry is kept until the message's `expires_at` plus a
//! margin: after that no correct sender resends it, and the table cannot grow without bound.

use std::collections::HashMap;
use std::time::Duration;

use adam_core::Timestamp;

use crate::{MessageId, SessionId, SessionMessage};

/// The ids a receiver has committed, per sender, until each message's expiry plus a margin.
#[derive(Debug)]
pub struct SeenIds {
    margin: Duration,
    seen: HashMap<(SessionId, MessageId), Timestamp>,
}

impl SeenIds {
    /// An empty table that keeps an entry until `margin` after the message's `expires_at`.
    pub fn new(margin: Duration) -> Self {
        Self {
            margin,
            seen: HashMap::new(),
        }
    }

    /// Whether `message` is a repeat the receiver already **committed**: prunes the entries past
    /// their expiry plus the margin, then answers.
    ///
    /// A message is recorded by [`remember`](Self::remember), after the receiver acked it, never
    /// when it was merely attempted: a send that failed (no route, a refusal, a timeout) must be
    /// retryable, and a retry answered `delivered` without a delivery would be a lie.
    pub fn contains(&mut self, from: &SessionId, id: MessageId, now: Timestamp) -> bool {
        self.prune(now);
        self.seen.contains_key(&(from.clone(), id))
    }

    /// Records `message` as committed, kept until its expiry plus the margin.
    ///
    /// It prunes the expired entries on the way.
    pub fn remember(
        &mut self,
        from: &SessionId,
        id: MessageId,
        expires_at: Timestamp,
        now: Timestamp,
    ) {
        self.prune(now);
        let keep_until = deadline(expires_at, self.margin);
        self.seen.insert((from.clone(), id), keep_until);
    }

    /// How many ids the table holds, for a test and an operator.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    /// Whether the table holds nothing.
    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// Forget the entries whose expiry plus the margin is before `now`.
    pub fn prune(&mut self, now: Timestamp) {
        self.seen.retain(|_, keep_until| *keep_until >= now);
    }
}

/// `expires_at` plus `margin`, saturating at [`Timestamp::MAX`].
fn deadline(expires_at: Timestamp, margin: Duration) -> Timestamp {
    let millis = expires_at
        .as_millisecond()
        .saturating_add(i64::try_from(margin.as_millis()).unwrap_or(i64::MAX));
    Timestamp::from_millisecond(millis).unwrap_or(Timestamp::MAX)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)] // a test asserts by unwrapping
mod tests {
    use super::*;
    use crate::SessionMessage;

    fn message(id: u8, from: &str, expires_at: Timestamp) -> SessionMessage {
        let mut msg = SessionMessage::text(
            SessionId::new(from).expect("an id"),
            SessionId::new("peer").expect("an id"),
            1,
            "hello",
            Timestamp::now(),
            expires_at,
        );
        msg.id = MessageId::from_bytes([id; 16]);
        msg
    }

    #[test]
    fn a_repeat_is_a_commit_and_another_senders_same_id_is_not() {
        let now = Timestamp::now();
        let later = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
        let mut seen = SeenIds::new(Duration::from_secs(60));
        let first = message(1, "a", later);
        let other_sender = message(1, "b", later);
        // Nothing is a commit until it is remembered.
        assert!(!seen.contains(&first.from, first.id, now));
        seen.remember(&first.from, first.id, first.expires_at, now);
        assert!(seen.contains(&first.from, first.id, now), "the same id");
        assert!(
            !seen.contains(&other_sender.from, other_sender.id, now),
            "the id is unique per sender, not globally"
        );
        seen.remember(
            &other_sender.from,
            other_sender.id,
            other_sender.expires_at,
            now,
        );
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn an_entry_is_forgotten_after_its_expiry_plus_the_margin() {
        let now = Timestamp::now();
        let expires = Timestamp::from_millisecond(now.as_millisecond() + 1_000).expect("a time");
        let mut seen = SeenIds::new(Duration::from_secs(10));
        let committed = message(2, "a", expires);
        seen.remember(&committed.from, committed.id, committed.expires_at, now);
        let just_inside =
            Timestamp::from_millisecond(now.as_millisecond() + 10_000).expect("a time");
        assert!(seen.contains(&committed.from, committed.id, just_inside));
        let past = Timestamp::from_millisecond(now.as_millisecond() + 12_000).expect("a time");
        assert!(
            !seen.contains(&committed.from, committed.id, past),
            "past expiry plus the margin the entry is gone"
        );
    }

    /// A send that failed is not a commit: the id is not remembered until the receiver acked, so a
    /// retry is not answered `delivered` without a delivery.
    #[test]
    fn a_message_is_remembered_only_when_the_caller_says_so() {
        let now = Timestamp::now();
        let later = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
        let mut seen = SeenIds::new(Duration::from_secs(60));
        let failed = message(3, "a", later);
        // A failed attempt checks the table and does not record.
        assert!(!seen.contains(&failed.from, failed.id, now));
        assert!(
            !seen.contains(&failed.from, failed.id, now),
            "still not committed"
        );
        assert_eq!(seen.len(), 0);
    }
}
