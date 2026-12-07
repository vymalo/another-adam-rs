//! The port a session sends a message to another session of the same person with (session
//! messaging, card C1).
//!
//! A **session** is a chain of rounds, and the truth is the latest round's `SessionHeader`
//! (`adam_runtime`). This crate adds the seam between two sessions of one person: a typed
//! [`SessionMessage`] handed to a [`SessionLink`], delivered into the receiver's committed inbox,
//! and answered by a **signed ack** or a coarse failure. It holds **no key and no signed wire
//! format**: the host injects a [`MessageSigner`] and a [`MessageVerifier`] (as it injects the
//! model's credentials, ADR 0047), and a [`Directory`] for the places sessions run in.
//!
//! **A notification is never the truth** (the repository's rule 5): what was delivered is the
//! receiver's committed inbox. The sender keeps **no outbox** past the `send` call — a second route
//! may reach the receiver twice, and the receiver's adapter drops a repeat by `(from, id)` until
//! the message's `expires_at` plus a margin (the edge's replay store is separate and stops a
//! replayed signature).
//!
//! The closed enums stay closed ([`AdapterKind`], [`Kind`], [`FailClass`], [`FailReason`]): a new
//! variant fails to compile in every host (rule 3). A [`SendError`] carries a class (rule 6), and
//! the precise reason never leaves the log (row 479).
//!
//! **This crate has no driver type in a trait signature** (rule 2): the in-process adapter and the
//! router are values, and the host's traits are its own.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod dedupe;
mod in_process;
mod router;

pub use dedupe::SeenIds;
pub use in_process::InProcessLink;
pub use router::{DEFAULT_SEND_DEADLINE, Router};

use std::fmt;
use std::sync::Arc;

use adam_core::Timestamp;
use async_trait::async_trait;
use bytes::Bytes;
use futures::stream::BoxStream;

/// The most bytes one message's body may hold: bigger is an artifact reference, not a message.
pub const MAX_BODY: usize = 64 * 1024;

/// The longest a [`SessionId`] or a place's id may be.
pub const MAX_ID: usize = 128;

/// A session's address: the conversation id of its host, opaque to this crate.
///
/// The person is **never** in it: the person comes from the certificate the host verifies.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

impl SessionId {
    /// The session id `value`, or why it is not one (empty, over [`MAX_ID`] bytes, or holding a
    /// control character).
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        check_id(value.into()).map(Self)
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The process a session's loop runs in, as the host knows it: the same value means the same
/// process, so the in-process adapter applies.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessId(String);

impl ProcessId {
    /// The process id `value`, or why it is not one.
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        check_id(value.into()).map(Self)
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The device a session's loop runs on, as the host knows it: the same device, another process.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(String);

impl DeviceId {
    /// The device id `value`, or why it is not one.
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        check_id(value.into()).map(Self)
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A LAN id a device saw: a peer adapter may find the other session on it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NetworkHint(String);

impl NetworkHint {
    /// The network hint `value`, or why it is not one.
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        check_id(value.into()).map(Self)
    }

    /// The hint as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where a session's loop runs, as the host knows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    /// The process; the same value means the in-process adapter applies.
    pub process: ProcessId,
    /// The device, when the host knows it: same device, another process.
    pub device: Option<DeviceId>,
    /// A LAN id the device saw, when the host knows it.
    pub network: Option<NetworkHint>,
}

impl Place {
    /// A place in `process`, with no device or network known.
    pub fn in_process(process: ProcessId) -> Self {
        Self {
            process,
            device: None,
            network: None,
        }
    }
}

/// Why an id is not one.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum IdError {
    /// An empty id.
    #[error("an id is never empty")]
    Empty,
    /// An id over [`MAX_ID`] bytes.
    #[error("an id is at most {MAX_ID} bytes")]
    TooLong,
    /// An id holding a control character.
    #[error("an id holds a control character")]
    Control,
}

impl adam_error::Classify for IdError {
    fn class(&self) -> adam_error::ErrorClass {
        adam_error::ErrorClass::Invalid
    }
}

fn check_id(value: String) -> Result<String, IdError> {
    if value.is_empty() {
        return Err(IdError::Empty);
    }
    if value.len() > MAX_ID {
        return Err(IdError::TooLong);
    }
    if value.chars().any(char::is_control) {
        return Err(IdError::Control);
    }
    Ok(value)
}

/// A message's identifier, chosen by the sender session: unique per sender.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId([u8; 16]);

impl MessageId {
    /// A fresh random id.
    pub fn new() -> Self {
        Self(*uuid::Uuid::new_v4().as_bytes())
    }

    /// The id of `bytes`.
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// The id's bytes.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// The id as lower-case hex, which is what a runtime `Inbound` carries.
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The id `text` names, or `None` when it is not 32 hex digits.
    pub fn parse_hex(text: &str) -> Option<Self> {
        if text.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
        }
        Some(Self(bytes))
    }
}

impl Default for MessageId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

/// What a message is. Closed on purpose, with one variant to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// A text message.
    Text,
}

impl Kind {
    /// Every kind, in the order an instrument should list them.
    pub const ALL: [Kind; 1] = [Self::Text];

    /// The wire word.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A message from one session to another of the same person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionMessage {
    /// Sender-chosen, unique per sender session.
    pub id: MessageId,
    /// The sending session.
    pub from: SessionId,
    /// The receiving session.
    pub to: SessionId,
    /// Per `(from, to)`, strictly increasing; a gap is allowed (a failed message leaves one).
    pub seq: u64,
    /// The message this one answers, when it answers one.
    pub in_reply_to: Option<MessageId>,
    /// When the sender sent it.
    pub sent_at: Timestamp,
    /// After this instant the receiver refuses it, and the adapter's id table may forget it.
    pub expires_at: Timestamp,
    /// What it is.
    pub kind: Kind,
    /// Its body, at most [`MAX_BODY`] bytes; bigger is an artifact reference.
    pub body: Bytes,
}

impl SessionMessage {
    /// A text message `body` from `from` to `to`, with a fresh id and the sequence number `seq`.
    ///
    /// It expires at `expires_at`; the caller picks it (the proposal is at most ten minutes ahead).
    pub fn text(
        from: SessionId,
        to: SessionId,
        seq: u64,
        body: impl Into<Bytes>,
        sent_at: Timestamp,
        expires_at: Timestamp,
    ) -> Self {
        Self {
            id: MessageId::new(),
            from,
            to,
            seq,
            in_reply_to: None,
            sent_at,
            expires_at,
            kind: Kind::Text,
            body: body.into(),
        }
    }

    /// Whether the body is within [`MAX_BODY`].
    pub fn fits(&self) -> bool {
        self.body.len() <= MAX_BODY
    }
}

/// The coarse class a sender is told (row 479). The precise reason is a log-only value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FailClass {
    /// The message was not delivered: retry later.
    NotDelivered,
    /// The receiver could not be reached at all.
    Unreachable,
}

impl FailClass {
    /// Every class, in the order an instrument should list them.
    pub const ALL: [FailClass; 2] = [Self::NotDelivered, Self::Unreachable];

    /// The wire word (`not_delivered` or `unreachable`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotDelivered => "not_delivered",
            Self::Unreachable => "unreachable",
        }
    }
}

impl fmt::Display for FailClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The precise reason a send failed: **log only**, never shown, never on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FailReason {
    /// No adapter applies to the pair of places.
    NoRoute,
    /// The receiver's key could not be resolved.
    NoKey,
    /// The message had expired before it was delivered.
    Expired,
    /// The body was over [`MAX_BODY`].
    TooLarge,
    /// The receiver refused the message.
    Refused,
    /// The receiver is not the sender's person.
    NotYourPerson,
    /// No signed ack arrived within the deadline.
    TimedOut,
}

impl FailReason {
    /// Every reason.
    pub const ALL: [FailReason; 7] = [
        Self::NoRoute,
        Self::NoKey,
        Self::Expired,
        Self::TooLarge,
        Self::Refused,
        Self::NotYourPerson,
        Self::TimedOut,
    ];

    /// The class the sender is told for this reason.
    pub const fn class(self) -> FailClass {
        match self {
            Self::NoRoute => FailClass::Unreachable,
            Self::TimedOut | Self::NoKey => FailClass::Unreachable,
            Self::Expired | Self::TooLarge | Self::Refused | Self::NotYourPerson => {
                FailClass::NotDelivered
            }
        }
    }
}

impl fmt::Display for FailReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoRoute => "no_route",
            Self::NoKey => "no_key",
            Self::Expired => "expired",
            Self::TooLarge => "too_large",
            Self::Refused => "refused",
            Self::NotYourPerson => "not_your_person",
            Self::TimedOut => "timed_out",
        })
    }
}

/// Why a send failed, as the sender is told it: the message's id and a coarse class.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("message {id} was not delivered ({class})")]
pub struct SendError {
    /// The message's id, so a model's tool result or a person names it.
    pub id: MessageId,
    /// The coarse class; the precise reason is in the log.
    pub class: FailClass,
}

impl SendError {
    /// The error for `id` and `reason`.
    pub fn of(id: MessageId, reason: FailReason) -> Self {
        Self {
            id,
            class: reason.class(),
        }
    }
}

impl adam_error::Classify for SendError {
    fn class(&self) -> adam_error::ErrorClass {
        match self.class {
            FailClass::NotDelivered | FailClass::Unreachable => adam_error::ErrorClass::Transient,
        }
    }
}

/// A message that arrived, with the token the receiver's host calls after it committed the
/// message to its inbox.
#[derive(Debug)]
pub struct Incoming {
    /// The message.
    pub msg: SessionMessage,
    /// The token: call [`AckToken::ack`] once the message is committed, or
    /// [`AckToken::fail`] with the reason it was not.
    pub ack: AckToken,
}

/// The receiver's handle on one delivery: the sender's `send` is waiting for it.
#[derive(Debug)]
pub struct AckToken {
    sender: Option<tokio::sync::oneshot::Sender<Result<(), FailReason>>>,
}

impl AckToken {
    /// The token, and the future the sender awaits.
    pub fn channel() -> (Self, tokio::sync::oneshot::Receiver<Result<(), FailReason>>) {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        (
            Self {
                sender: Some(sender),
            },
            receiver,
        )
    }

    /// The message was committed to the receiver's inbox: the send succeeds.
    pub fn ack(mut self) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Ok(()));
        }
    }

    /// The message was not committed, for `reason`: the send fails with its class.
    pub fn fail(mut self, reason: FailReason) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Err(reason));
        }
    }
}

impl Drop for AckToken {
    /// A token dropped without an answer means the receiver did not commit the message: the
    /// sender is told `Refused` rather than waiting for its deadline.
    fn drop(&mut self) {
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Err(FailReason::Refused));
        }
    }
}

/// What a delivered send answers: the message's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delivered {
    /// The message's id.
    pub id: MessageId,
}

/// The failure notice a sender's own inbox receives when its `send` failed and its caller is
/// gone (row 427): `session.delivery_failed`, with the id and the class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryFailed {
    /// The message that was not delivered.
    pub id: MessageId,
    /// The class the sender was told.
    pub class: FailClass,
    /// The session it was for.
    pub to: SessionId,
}

impl DeliveryFailed {
    /// The runtime `Inbound` kind (C11, ANR-1725, wires it into the loop).
    pub const KIND: &'static str = "session.delivery_failed";

    /// The payload a runtime `Inbound` carries: the id and the class, never a body.
    pub fn payload(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id.hex(),
            "class": self.class.as_str(),
            "to": self.to.as_str(),
        })
    }
}

/// Who a signed message is for: part of the signed context, never in the message.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Audience(String);

impl Audience {
    /// The audience `value`, or why it is not one.
    pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
        check_id(value.into()).map(Self)
    }

    /// The audience as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A message the host signed: its wire bytes, opaque to this crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed(Bytes);

impl Signed {
    /// The signed bytes.
    pub fn new(bytes: impl Into<Bytes>) -> Self {
        Self(bytes.into())
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &Bytes {
        &self.0
    }
}

/// Why the host could not sign.
#[derive(Debug, thiserror::Error)]
#[error("the message could not be signed: {reason}")]
pub struct SignError {
    /// Why, for the log; never a key or a signed byte.
    pub reason: String,
}

impl adam_error::Classify for SignError {
    fn class(&self) -> adam_error::ErrorClass {
        adam_error::ErrorClass::Unauthenticated
    }
}

/// Why the host could not verify.
#[derive(Debug, thiserror::Error)]
#[error("the message could not be verified: {reason}")]
pub struct VerifyError {
    /// Why, for the log; never a key or a signed byte.
    pub reason: String,
}

impl adam_error::Classify for VerifyError {
    fn class(&self) -> adam_error::ErrorClass {
        adam_error::ErrorClass::Unauthenticated
    }
}

/// The host's signer: it holds the key, never this crate (as `ModelCredentials`, ADR 0047).
#[async_trait]
pub trait MessageSigner: Send + Sync + 'static {
    /// Sign `message` for `audience`.
    async fn sign(
        &self,
        message: &SessionMessage,
        audience: &Audience,
    ) -> Result<Signed, SignError>;
}

/// The host's verifier: it checks the signature and that the sender is the receiver's person.
#[async_trait]
pub trait MessageVerifier: Send + Sync + 'static {
    /// Verify `signed` for `audience`, answering the message it carries.
    async fn verify(
        &self,
        signed: &Signed,
        audience: &Audience,
    ) -> Result<SessionMessage, VerifyError>;
}

/// The host's registry of where sessions run: person-scoped, never a person id in clear.
#[async_trait]
pub trait Directory: Send + Sync + 'static {
    /// Where `session` runs, or `None` when the person's registry does not know it.
    async fn place_of(&self, session: &SessionId) -> Option<Place>;
}

/// The port: a session sends a message to another session of the same person.
#[async_trait]
pub trait SessionLink: Send + Sync + 'static {
    /// Send `message`, answering when the receiver's signed ack arrives or with a coarse failure.
    ///
    /// The caller keeps no outbox: a second route may deliver twice, and the receiver drops the
    /// repeat.
    async fn send(&self, message: SessionMessage) -> Result<Delivered, SendError>;

    /// The messages for `me`, each with the token to call once it is committed.
    fn subscribe(&self, me: SessionId) -> BoxStream<'static, Incoming>;
}

/// A link a host shares with what sends on it (a tool, a pump): the port behind one pointer.
pub type DynSessionLink = Arc<dyn SessionLink>;

/// Which adapter a link is: closed on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdapterKind {
    /// The other session runs in this process.
    InProcess,
    /// The other session runs on this device or this network.
    Peer,
    /// The other session is elsewhere; a relay carries it.
    Relay,
}

impl AdapterKind {
    /// Every kind, nearest first: the router's order.
    pub const ALL: [AdapterKind; 3] = [Self::InProcess, Self::Peer, Self::Relay];

    /// The wire word.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProcess => "in_process",
            Self::Peer => "peer",
            Self::Relay => "relay",
        }
    }
}

impl fmt::Display for AdapterKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One route a [`Router`] may take: a [`SessionLink`] that knows which pairs of places it reaches.
#[async_trait]
pub trait LinkAdapter: SessionLink {
    /// Which adapter this is.
    fn kind(&self) -> AdapterKind;

    /// Whether this adapter can carry a message from `me` to `peer`.
    fn can_reach(&self, me: &Place, peer: &Place) -> bool;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)] // a test asserts by unwrapping
mod tests {
    use super::*;
    use adam_error::Classify as _;

    #[test]
    fn an_id_is_not_empty_long_or_control() {
        assert!(SessionId::new("c-1").is_ok());
        assert_eq!(
            SessionId::new("").unwrap_err().class(),
            adam_error::ErrorClass::Invalid
        );
        assert_eq!(
            SessionId::new("x".repeat(MAX_ID + 1)).unwrap_err(),
            IdError::TooLong
        );
        assert_eq!(SessionId::new("a\nb").unwrap_err(), IdError::Control);
    }

    #[test]
    fn a_message_id_round_trips_as_hex() {
        let id = MessageId::new();
        assert_eq!(MessageId::parse_hex(&id.hex()), Some(id));
        assert_eq!(MessageId::parse_hex("not-hex"), None);
        assert_eq!(MessageId::parse_hex(&"z".repeat(32)), None);
    }

    #[test]
    fn every_reason_has_a_class_and_the_closed_sets_are_complete() {
        for reason in FailReason::ALL {
            assert!(matches!(
                reason.class(),
                FailClass::NotDelivered | FailClass::Unreachable
            ));
        }
        assert_eq!(FailClass::NotDelivered.as_str(), "not_delivered");
        assert_eq!(FailClass::Unreachable.as_str(), "unreachable");
        assert_eq!(AdapterKind::ALL.len(), 3);
        assert_eq!(Kind::ALL, [Kind::Text]);
        assert_eq!(Kind::Text.as_str(), "text");
    }

    #[test]
    fn a_send_error_carries_the_message_and_a_transient_class() {
        let id = MessageId::new();
        let error = SendError::of(id, FailReason::TimedOut);
        assert_eq!(error.id, id);
        assert_eq!(error.class, FailClass::Unreachable);
        assert_eq!(error.class(), adam_error::ErrorClass::Transient);
    }

    #[test]
    fn a_delivery_failed_payload_names_the_id_and_class() {
        let notice = DeliveryFailed {
            id: MessageId::from_bytes([1; 16]),
            class: FailClass::Unreachable,
            to: SessionId::new("peer").expect("an id"),
        };
        let payload = notice.payload();
        assert_eq!(payload["id"], "01010101010101010101010101010101");
        assert_eq!(payload["class"], "unreachable");
        assert_eq!(payload["to"], "peer");
        assert_eq!(DeliveryFailed::KIND, "session.delivery_failed");
    }

    #[test]
    fn a_body_over_the_bound_does_not_fit() {
        let from = SessionId::new("a").expect("an id");
        let to = SessionId::new("b").expect("an id");
        let now = Timestamp::now();
        let mut msg = SessionMessage::text(from, to, 1, vec![0u8; MAX_BODY + 1], now, now);
        assert!(!msg.fits());
        msg.body = Bytes::from_static(b"ok");
        assert!(msg.fits());
    }
}
