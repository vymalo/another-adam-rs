//! The transport: how a client reaches the server, and how the server hears it.
//!
//! One connection carries one command (see [`protocol`](crate::protocol)); what the connection is made of
//! is this module's business and nothing else's. The server accepts a [`Listener`], the client
//! connects through [`Transport::connect`], and both then hold a byte stream. [`Native`] is the
//! transport of the target:
//!
//! | Target | [`Native`] | The address is | Only the user can reach it because |
//! |---|---|---|---|
//! | Unix | [`unix::UnixTransport`] | a socket path | the socket is made inside a `0700` directory, set to `0600`, then renamed into place |
//! | Windows | `windows::PipeTransport` | a pipe name, `\\.\pipe\...` | the pipe has a DACL with one entry, for the user of the process (`adam-owner-pipe`) |
//!
//! Both are held to `testkit::conformance`. A new transport implements [`Transport`] and
//! [`Listener`], runs the suite, and nothing else in the crate changes.
//!
//! The module writes no log line: an address is the operator's to know, and it is not a secret, but
//! it is not repeated here either.

use std::fmt;
use std::future::Future;
use std::io;
use std::path::Path;

use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod windows;

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

#[cfg(not(any(unix, windows)))]
compile_error!("adam-git-sandbox has a transport for Unix and Windows targets only");

/// The server at the address was made by another account, or by one that cannot be examined. The
/// client has written nothing to it. It travels as the source of an [`io::ErrorKind::PermissionDenied`]
/// error from [`Transport::connect`]; [`ForeignServer::is`] tells it from any other.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("the server at the address does not run as this user")]
pub struct ForeignServer;

impl ForeignServer {
    /// The error [`Transport::connect`] gives for it.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn into_io() -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, Self)
    }

    /// Whether `error` is the one [`into_io`](Self::into_io) makes.
    #[must_use]
    pub fn is(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::PermissionDenied
            && error.get_ref().is_some_and(|inner| inner.is::<Self>())
    }
}

/// A byte stream that carries one conversation.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> Stream for T {}

/// The way a server listens at an address and a client reaches it.
pub trait Transport: Send + Sync + 'static {
    /// What the server holds for each client.
    type Accepted: Stream;
    /// What a client holds.
    type Connected: Stream;
    /// The server's end.
    type Listener: Listener<Stream = Self::Accepted>;

    /// Start listening at `address`, so that **only the user of this process can connect**, and
    /// so that the address is never reachable by anyone else, not even for a moment.
    ///
    /// An address that something already answers on is an error, and so is one that is taken by
    /// something that is not what this transport makes. An address that a dead server left behind is
    /// taken over. Call it inside a Tokio runtime.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped it; `InvalidInput` for an address this transport cannot use.
    fn bind(address: &Path) -> io::Result<Self::Listener>;

    /// Connect to the server at `address`. Never falls back to anything else: no server, no
    /// stream.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped it; `InvalidInput` for an address this transport cannot use.
    fn connect(address: &Path) -> impl Future<Output = io::Result<Self::Connected>> + Send;
}

/// The server's end of a [`Transport`].
pub trait Listener: Send + fmt::Debug + 'static {
    /// What `accept` gives.
    type Stream: Stream;

    /// Wait for a client. Cancelling the future loses no client: a client that connects while
    /// nothing waits is taken by the next call.
    ///
    /// # Errors
    ///
    /// The I/O error of the accept. The listener stays usable.
    fn accept(&mut self) -> impl Future<Output = io::Result<Self::Stream>> + Send;

    /// Stop listening and give the address up, so that a client that connects after this fails.
    /// Streams that were accepted are not touched. Best effort, and once is enough.
    ///
    /// The address is given up **once the runtime has run**, not in the same turn: a transport may
    /// hold it until its reactor has processed what the release cancelled (a Windows pipe does), and
    /// [`Transport::bind`] is synchronous. A caller that binds the address again right after `close`
    /// (or after dropping the listener) lets the runtime run and tries again. The squatter guard of
    /// `bind` is not part of this: an address that something else answers on stays an error.
    fn close(&mut self);
}

/// The transport of the target this crate is built for.
#[cfg(unix)]
pub type Native = unix::UnixTransport;
/// The transport of the target this crate is built for.
#[cfg(windows)]
pub type Native = windows::PipeTransport;

/// What the server holds for a client, on this target.
pub(crate) type Accepted = <Native as Transport>::Accepted;
/// The server's end, on this target.
pub(crate) type NativeListener = <Native as Transport>::Listener;
