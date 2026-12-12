//! The Unix transport: a stream socket at a path, mode `0600`.

use std::future::Future;
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, FileTypeExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use tokio::net::{UnixListener, UnixStream};

use super::{Listener, Transport};

/// A stream socket at a path.
#[derive(Debug, Clone, Copy)]
pub struct UnixTransport;

/// The listening socket and the path it was made at.
#[derive(Debug)]
pub struct UnixSocketListener {
    inner: UnixListener,
    path: PathBuf,
}

impl Transport for UnixTransport {
    type Accepted = UnixStream;
    type Connected = UnixStream;
    type Listener = UnixSocketListener;

    fn bind(address: &Path) -> io::Result<Self::Listener> {
        make_room(address)?;
        let inner = bind_private(address)?;
        Ok(UnixSocketListener {
            inner,
            path: address.to_path_buf(),
        })
    }

    fn connect(address: &Path) -> impl Future<Output = io::Result<Self::Connected>> + Send {
        UnixStream::connect(address)
    }
}

impl Listener for UnixSocketListener {
    type Stream = UnixStream;

    async fn accept(&mut self) -> io::Result<Self::Stream> {
        self.inner.accept().await.map(|(stream, _)| stream)
    }

    fn close(&mut self) {
        // Only a socket is removed, whatever has been put at the path since.
        if std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.file_type().is_socket()) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Clear `path` for a new socket: nothing there, or a socket nobody answers on.
fn make_room(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(meta) if meta.file_type().is_socket() => {
            match std::os::unix::net::UnixStream::connect(path) {
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "a server already answers on this socket",
                )),
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
                    std::fs::remove_file(path)
                }
                Err(e) => Err(e),
            }
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the path exists and is not a socket; it is not replaced",
        )),
    }
}

/// Bind `path` so that it never exists with a mode other than `0600`.
///
/// The socket is bound inside a fresh `0700` directory next to `path`, made `0600`, then renamed
/// into place. The process-wide umask is not touched: a thread that creates a file or a
/// directory while it was changed would get the wrong mode (a directory without `x` fails with
/// `PermissionDenied`).
fn bind_private(path: &Path) -> io::Result<UnixListener> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let stage = parent.join(format!(
        ".bind-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::DirBuilder::new().mode(0o700).create(&stage)?;
    let staged = stage.join("s");
    let placed = UnixListener::bind(&staged).and_then(|listener| {
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&staged, path)?;
        Ok(listener)
    });
    let _ = std::fs::remove_file(&staged);
    let _ = std::fs::remove_dir(&stage);
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::testkit;

    #[tokio::test]
    async fn the_unix_transport_conforms() {
        let dir = tempfile::tempdir().unwrap();
        testkit::conformance::<UnixTransport>(&dir.path().join("t.sock")).await;
    }

    #[tokio::test]
    async fn the_socket_is_mode_0600_and_no_staging_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let _listener = UnixTransport::bind(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("t.sock")]);
    }

    #[tokio::test]
    async fn a_path_that_is_not_a_socket_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, b"mine").unwrap();
        let e = UnixTransport::bind(&path).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    }

    #[tokio::test]
    async fn close_removes_a_socket_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let mut listener = UnixTransport::bind(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"put there since").unwrap();
        listener.close();
        assert_eq!(std::fs::read(&path).unwrap(), b"put there since");
    }
}
