//! The conformance suite of a [`Transport`]: what the server and the client rely on.
//!
//! [`conformance`] runs every case against one address and panics, with the case's name, at the
//! first that fails. Each transport of the crate runs it in its own tests; a new transport does
//! the same. The cases are written against the traits, so none of them knows a socket from a pipe.

#![allow(clippy::expect_used)] // a conformance suite fails by panicking, with the case named

use std::path::Path;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{Listener, Transport};

/// How long a case waits for a step that should be immediate.
const STEP: Duration = Duration::from_secs(20);

/// How long to let the runtime run between two tries while an address is being given up.
const SETTLE: Duration = Duration::from_millis(10);

/// Bind `address` for a case that follows one that gave it up (by `close` or by dropping the
/// listener, and by dropping its streams).
///
/// The contract of `close` is that the address is given up **once the runtime has run**, not in the
/// same turn: Windows keeps a pipe instance until the reactor has processed the completion of the
/// operation that was cancelled when its handle was dropped, and `bind` is synchronous, so it
/// cannot wait for that. So this lets the runtime run and tries again, for at most [`STEP`], and
/// panics with the last error. It is the only place that retries: a bind that must fail, as in case
/// 5, calls `T::bind` once, and a transport that never gives the address up still fails here.
async fn rebind<T: Transport>(address: &Path, case: &str) -> T::Listener {
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        match T::bind(address) {
            Ok(listener) => return listener,
            Err(e) => {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "{case}: the address was not given up within {STEP:?}: {e}"
                );
                tokio::time::sleep(SETTLE).await;
            }
        }
    }
}

async fn step<T>(what: &str, future: impl Future<Output = T>) -> T {
    match tokio::time::timeout(STEP, future).await {
        Ok(value) => value,
        Err(_) => panic!("transport conformance: timed out: {what}"),
    }
}

/// Run every case on `address`, an address nothing is using. Call it inside a Tokio runtime.
///
/// The cases:
///
/// 1. nobody listens: `connect` is an error, never a stream;
/// 2. bytes go both ways, in order, and a payload larger than any buffer arrives whole;
/// 3. a client that closes is the end of the file for the server, and the other way round;
/// 4. several clients at once each get a stream of their own;
/// 5. an address that is answered on cannot be bound again, and the first server is not harmed;
/// 6. `close` gives the address up: `connect` fails, and a new `bind` works;
/// 7. a listener that is dropped without `close` leaves an address that a new `bind` takes over.
///
/// "Gives the address up" means **once the runtime has run**, not in the same turn as `close` or
/// the drop of the last stream. A transport may hold the address until its reactor has processed
/// what the drop cancelled (a Windows pipe does), and `bind` is synchronous. So a case that binds
/// an address the previous case gave up lets the runtime run and tries again, for at most
/// `STEP` (`rebind`); case 6 polls `connect` until it is refused, then binds once. The bind of
/// case 5 that must fail is a single try.
///
/// # Panics
///
/// At the first case that fails.
pub async fn conformance<T: Transport>(address: &Path) {
    nobody_listens::<T>(address).await;
    bytes_both_ways::<T>(address).await;
    end_of_file_both_ways::<T>(address).await;
    clients_at_once::<T>(address).await;
    taken_address::<T>(address).await;
    close_gives_the_address_up::<T>(address).await;
    a_dropped_listener_is_taken_over::<T>(address).await;
}

async fn nobody_listens<T: Transport>(address: &Path) {
    let stream = step("connect to nothing", T::connect(address)).await;
    assert!(
        stream.is_err(),
        "case 1: connect with no server gave a stream"
    );
}

async fn bytes_both_ways<T: Transport>(address: &Path) {
    let mut listener = T::bind(address).expect("case 2: bind");
    let (accepted, connected) = tokio::join!(
        step("accept", listener.accept()),
        step("connect", T::connect(address))
    );
    let (mut server, mut client) = (
        accepted.expect("case 2: accept"),
        connected.expect("case 2: connect"),
    );
    let upstream: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
    let downstream: Vec<u8> = (0..700_000u32).map(|i| (i % 241) as u8).collect();
    let (up, down) = (upstream.clone(), downstream.clone());
    let server_side = async {
        let (mut from, mut to) = tokio::io::split(&mut server);
        let mut got = vec![0u8; up.len()];
        let read = from.read_exact(&mut got);
        let write = async {
            to.write_all(&down).await?;
            to.flush().await
        };
        // Read and write at once: a transport that cannot would deadlock on the large payloads.
        let (read, write) = tokio::join!(read, write);
        read.expect("case 2: server read");
        write.expect("case 2: server write");
        got
    };
    let client_side = async {
        let (mut from, mut to) = tokio::io::split(&mut client);
        let mut got = vec![0u8; down.len()];
        let read = from.read_exact(&mut got);
        let write = async {
            to.write_all(&upstream).await?;
            to.flush().await
        };
        let (read, write) = tokio::join!(read, write);
        read.expect("case 2: client read");
        write.expect("case 2: client write");
        got
    };
    let (at_server, at_client) =
        step("exchange", async { tokio::join!(server_side, client_side) }).await;
    assert!(
        at_server == up,
        "case 2: the server got other bytes than the client sent"
    );
    assert!(
        at_client == downstream,
        "case 2: the client got other bytes than the server sent"
    );
    listener.close();
}

async fn end_of_file_both_ways<T: Transport>(address: &Path) {
    let mut listener = rebind::<T>(address, "case 3: bind").await;
    for client_closes in [true, false] {
        let (accepted, connected) = tokio::join!(
            step("accept", listener.accept()),
            step("connect", T::connect(address))
        );
        let (mut server, mut client) = (
            accepted.expect("case 3: accept"),
            connected.expect("case 3: connect"),
        );
        let mut byte = [0u8; 1];
        if client_closes {
            drop(client);
            let n = step("read at the server", server.read(&mut byte)).await;
            assert!(
                matches!(n, Ok(0) | Err(_)),
                "case 3: the server did not see the client go"
            );
        } else {
            drop(server);
            let n = step("read at the client", client.read(&mut byte)).await;
            assert!(
                matches!(n, Ok(0) | Err(_)),
                "case 3: the client did not see the server go"
            );
        }
    }
    listener.close();
}

async fn clients_at_once<T: Transport>(address: &Path) {
    const CLIENTS: u8 = 8;
    let mut listener = rebind::<T>(address, "case 4: bind").await;
    let mut clients = Vec::new();
    for id in 0..CLIENTS {
        let address = address.to_path_buf();
        clients.push(tokio::spawn(async move {
            let mut stream = step("connect", T::connect(&address))
                .await
                .expect("case 4: connect");
            stream.write_all(&[id]).await.expect("case 4: client write");
            let mut echo = [0u8; 1];
            step("echo", stream.read_exact(&mut echo))
                .await
                .expect("case 4: client read");
            assert_eq!(
                echo[0],
                id.wrapping_add(100),
                "case 4: an answer for another client"
            );
        }));
    }
    for _ in 0..CLIENTS {
        let mut stream = step("accept", listener.accept())
            .await
            .expect("case 4: accept");
        let mut id = [0u8; 1];
        step("read id", stream.read_exact(&mut id))
            .await
            .expect("case 4: server read");
        stream
            .write_all(&[id[0].wrapping_add(100)])
            .await
            .expect("case 4: server write");
        stream.flush().await.expect("case 4: server flush");
        // Held until the client has read its answer.
        let mut rest = [0u8; 1];
        let _ = step("client done", stream.read(&mut rest)).await;
    }
    for client in clients {
        client.await.expect("case 4: a client panicked");
    }
    listener.close();
}

async fn taken_address<T: Transport>(address: &Path) {
    let mut first = rebind::<T>(address, "case 5: bind").await;
    assert!(
        T::bind(address).is_err(),
        "case 5: an address that is answered on was bound a second time"
    );
    let (accepted, connected) = tokio::join!(
        step("accept", first.accept()),
        step("connect", T::connect(address))
    );
    accepted.expect("case 5: the first server stopped working after a second bind failed");
    connected.expect("case 5: connect after a failed second bind");
    first.close();
}

async fn close_gives_the_address_up<T: Transport>(address: &Path) {
    let mut listener = rebind::<T>(address, "case 6: bind").await;
    listener.close();
    // Once the runtime has run, nothing answers: poll until `connect` is refused.
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        let stream = step("connect after close", T::connect(address)).await;
        if stream.is_err() {
            break;
        }
        drop(stream);
        assert!(
            tokio::time::Instant::now() < deadline,
            "case 6: connect still worked {STEP:?} after close"
        );
        tokio::time::sleep(SETTLE).await;
    }
    let mut again = T::bind(address).expect("case 6: bind after close, once connect is refused");
    again.close();
}

async fn a_dropped_listener_is_taken_over<T: Transport>(address: &Path) {
    let listener = rebind::<T>(address, "case 7: bind").await;
    drop(listener);
    let mut again = rebind::<T>(address, "case 7: bind over a dead server").await;
    again.close();
}
