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

    /// Whether `message` is new: `true` the first time, `false` for a repeat.
    ///
    /// It records the message and prunes the entries that are past their expiry plus the margin.
    pub fn admit(&mut self, message: &SessionMessage, now: Timestamp) -> bool {
        self.prune(now);
        let key = (message.from.clone(), message.id);
        if self.seen.contains_key(&key) {
            return false;
        }
        let keep_until = deadline(message.expires_at, self.margin);
        self.seen.insert(key, keep_until);
        true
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
    fn a_repeat_is_dropped_and_another_senders_same_id_is_not() {
        let now = Timestamp::now();
        let later = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
        let mut seen = SeenIds::new(Duration::from_secs(60));
        assert!(seen.admit(&message(1, "a", later), now));
        assert!(!seen.admit(&message(1, "a", later), now), "the same id");
        assert!(
            seen.admit(&message(1, "b", later), now),
            "the id is unique per sender, not globally"
        );
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn an_entry_is_forgotten_after_its_expiry_plus_the_margin() {
        let now = Timestamp::now();
        let expires = Timestamp::from_millisecond(now.as_millisecond() + 1_000).expect("a time");
        let mut seen = SeenIds::new(Duration::from_secs(10));
        assert!(seen.admit(&message(2, "a", expires), now));
        let just_inside =
            Timestamp::from_millisecond(now.as_millisecond() + 10_000).expect("a time");
        assert!(!seen.admit(&message(2, "a", expires), just_inside));
        let past = Timestamp::from_millisecond(now.as_millisecond() + 12_000).expect("a time");
        assert!(
            seen.admit(&message(2, "a", expires), past),
            "past expiry plus the margin the entry is gone"
        );
    }
}
