//! The Windows transport: a named pipe that only the user of the process can open.
//!
//! *Unverified*: it type-checks for `x86_64-pc-windows-gnu` and has not been run, because the
//! machine it was written on is Linux. [`testkit::conformance`](super::testkit::conformance) runs
//! against it in this module's tests, on a Windows runner.
//!
//! The client checks who made the server end before it sends anything: the process behind the pipe
//! must run as the same user (`adam_owner_pipe::open_client`), else the connect fails with
//! [`ForeignServer`] and the request is never written. The DACL keeps others out of the pipe; this
//! keeps the client out of a pipe that somebody else made first.
//!
//! The server makes the first instance of the pipe with the first-instance flag, so a process that
//! made the name before it (a squatter) makes the bind fail instead of receiving the clients. Every
//! instance has the DACL of `adam_owner_pipe`: one entry, for the user of the process. A client
//! that connects while every instance is busy waits and tries again.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::time::Duration;

use adam_owner_pipe::{ExpectedOwner, OwnerOnly, WrongServer, open_client, validate_name};
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer};

use super::{ForeignServer, Listener, Transport};

/// `ERROR_PIPE_BUSY`: the pipe exists and every instance has a client.
const ERROR_PIPE_BUSY: i32 = 231;
/// How long a client waits between tries while the pipe is busy, and how many times it tries.
const BUSY_WAIT: Duration = Duration::from_millis(50);
const BUSY_TRIES: u32 = 100;

/// A named pipe, `\\.\pipe\...`.
#[derive(Debug, Clone, Copy)]
pub struct PipeTransport;

/// The pipe instances of a server: one waits for the next client.
#[derive(Debug)]
pub struct PipeListener {
    rule: OwnerOnly,
    name: OsString,
    /// The instance that waits for a client; `None` after `close`, or when the one after the last
    /// client could not be made (the next `accept` makes it, and fails if it cannot).
    waiting: Option<NamedPipeServer>,
    closed: bool,
}

fn invalid(address: &Path) -> io::Result<()> {
    validate_name(address.as_os_str()).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
}

impl Transport for PipeTransport {
    type Accepted = NamedPipeServer;
    type Connected = NamedPipeClient;
    type Listener = PipeListener;

    fn bind(address: &Path) -> io::Result<Self::Listener> {
        invalid(address)?;
        let rule = OwnerOnly::current_user()?;
        let name = address.as_os_str().to_owned();
        // The first instance: refused when the name is taken, which is the guard against a squatter.
        let first = rule.create(&name, true)?;
        Ok(PipeListener {
            rule,
            name,
            waiting: Some(first),
            closed: false,
        })
    }

    async fn connect(address: &Path) -> io::Result<Self::Connected> {
        invalid(address)?;
        let mut tries = 0;
        loop {
            // The server end is checked before the client sends a byte: it must run as this user.
            match open_client(address.as_os_str(), &ExpectedOwner::CurrentUser) {
                Ok(client) => return Ok(client),
                Err(e) if e.get_ref().is_some_and(|inner| inner.is::<WrongServer>()) => {
                    return Err(ForeignServer::into_io());
                }
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && tries < BUSY_TRIES => {
                    tries += 1;
                    tokio::time::sleep(BUSY_WAIT).await;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl Listener for PipeListener {
    type Stream = NamedPipeServer;

    async fn accept(&mut self) -> io::Result<Self::Stream> {
        if self.closed {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "closed"));
        }
        if self.waiting.is_none() {
            self.waiting = Some(self.rule.create(&self.name, false)?);
        }
        if let Some(waiting) = &self.waiting {
            // The only await. Cancelled here, the waiting instance is still in `self` and a client
            // that connected meanwhile is taken by the next call.
            waiting.connect().await?;
        }
        // The next instance first, so that a client that comes now finds the pipe; if it cannot
        // be made the client in hand is still served, and the next `accept` tries again.
        let next = self.rule.create(&self.name, false).ok();
        std::mem::replace(&mut self.waiting, next)
            .ok_or_else(|| io::Error::other("no pipe instance was waiting"))
    }

    fn close(&mut self) {
        // A pipe goes when its last handle does: dropping the waiting instance is giving the name up
        // (accepted streams keep theirs until their command ends).
        self.closed = true;
        self.waiting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::testkit;

    #[tokio::test]
    async fn the_pipe_transport_conforms() {
        let name = format!(r"\\.\pipe\adam-git-sandbox-test-{}", std::process::id());
        testkit::conformance::<PipeTransport>(Path::new(&name)).await;
    }

    #[tokio::test]
    async fn a_client_connects_to_a_server_of_its_own_account() {
        let name = format!(r"\\.\pipe\adam-git-sandbox-own-{}", std::process::id());
        let mut listener = PipeTransport::bind(Path::new(&name)).unwrap();
        let (accepted, connected) =
            tokio::join!(listener.accept(), PipeTransport::connect(Path::new(&name)));
        accepted.unwrap();
        connected.unwrap();
    }

    #[tokio::test]
    async fn an_address_that_is_not_a_pipe_name_is_invalid_input() {
        let e = PipeTransport::bind(Path::new(r"C:\git.sock")).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        let e = PipeTransport::connect(Path::new(r"\\other\pipe\git"))
            .await
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }
}
