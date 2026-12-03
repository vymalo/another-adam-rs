//! The process's tracing subscriber, composed once for every adam binary: JSON `fmt()`, and the
//! OTel layer beside it when `OTEL_EXPORTER_OTLP_ENDPOINT` is set ([ADR 0075]).
//!
//! Four binaries wrote their own copy of this composition (ANR-1412); it lives here so that one
//! behaviour — off unless an endpoint is set, a refused setting is a warning and never an exit —
//! has one implementation and one pair of tests.
//!
//! [ADR 0075]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0075-metrics-and-traces-are-off-by-default-and-say-nothing-about-a-person.md

use tracing::Subscriber;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::Layer as _;
use tracing_subscriber::Registry;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt as _;

use crate::logs::Logs;
use crate::{Otel, OtelLayer, Settings, SettingsError};

/// Installs the process's subscriber and starts the exporter the environment names.
///
/// The subscriber is the JSON `fmt()` layer every binary already wrote, with the OTel layer beside
/// it. `None` when `OTEL_EXPORTER_OTLP_ENDPOINT` is unset: no exporter, no task, and the `fmt()`
/// layer alone. A setting this crate refuses, or an exporter it cannot build, is one warning line
/// and tracing stays off: a trace is never a reason a run fails (ADR 0075).
///
/// Call it from an async `main`: the exporter's batch task runs on the process's Tokio runtime.
pub fn init(filter: EnvFilter) -> Option<Otel> {
    init_with(filter, Settings::from_env())
}

/// [`init`] with the settings already read: `Settings::from_lookup` over the configuration in
/// force (ADR 0099), so the file's `otel.*` keys apply.
pub fn init_with(filter: EnvFilter, settings: Result<Settings, SettingsError>) -> Option<Otel> {
    let (otel, problem) = start(settings);
    compose(filter, otel.as_ref()).init();
    if let Some(problem) = problem {
        tracing::warn!(error = %problem, "tracing export is off");
    }
    otel
}

/// The settings then [`Otel::start`], with a refusal as a line rather than an exit.
fn start(settings: Result<Settings, SettingsError>) -> (Option<Otel>, Option<String>) {
    let settings = match settings {
        Ok(settings) => settings,
        Err(error) => return (None, Some(error.to_string())),
    };
    match Otel::start(&settings) {
        Ok(otel) => (otel, None),
        Err(error) => (None, Some(error.to_string())),
    }
}

/// The subscriber: the `fmt()` layer, and the OTel layer beside it.
///
/// `otel` is `None` when tracing is off, and an `Option<Layer>` composes as no layer at all.
fn compose(filter: EnvFilter, otel: Option<&Otel>) -> impl Subscriber + Send + Sync + 'static {
    // The same filter on the logs layer: without it, a per-layer filter leaves `Logs` enabled for
    // every event in the process, so the collector would receive TRACE-level events from every
    // dependency whatever `RUST_LOG` says (and the message is not allowlisted).
    Registry::default()
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .with_filter(filter.clone()),
        )
        .with(otel_layer(otel))
        .with(logs_layer(otel).with_filter(filter))
}

/// The logs half of [`compose`]: `None` when tracing is off, so no record is built.
fn logs_layer(otel: Option<&Otel>) -> Option<Logs> {
    otel.map(|otel| Logs::new(otel.logger_provider()))
}

/// The OTel half of [`compose`]: `None` when tracing is off, so no layer is built.
fn otel_layer<S>(otel: Option<&Otel>) -> Option<OtelLayer<S>>
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    otel.map(|otel| otel.layer())
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    use super::*;

    /// Off is off: with no endpoint no exporter is built and no OTel layer is composed.
    #[test]
    fn without_an_endpoint_nothing_is_built_and_no_layer_is_composed() {
        // A blank endpoint is unset, and a name the crate does not read changes nothing.
        let settings = Settings::from_pairs([
            (crate::ENDPOINT_VAR, "  "),
            ("OTEL_SOMETHING_ELSE", "http://collector:4318"),
        ])
        .expect("settings");
        assert!(!settings.is_enabled());
        // Outside a Tokio runtime: an endpoint would answer `NoRuntime` here, so `Ok(None)` is
        // proof that nothing was built.
        let otel = Otel::start(&settings).expect("off is not an error");
        assert!(otel.is_none(), "an exporter was built without an endpoint");
        assert!(
            otel_layer::<Registry>(otel.as_ref()).is_none(),
            "an OTel layer was composed without an endpoint"
        );
    }

    /// The other half: the composition posts one run span to a collector over OTLP/HTTP.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_run_span_reaches_a_loopback_collector() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        listener.set_nonblocking(true).expect("nonblocking");
        let (send, received) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .expect("timeout");
                        let request = read_request(&mut stream);
                        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
                        let _ = send.send(request);
                        return;
                    }
                    Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() > deadline {
                            let _ = send.send(Vec::new());
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => {
                        let _ = send.send(Vec::new());
                        return;
                    }
                }
            }
        });

        let settings = Settings::enabled(format!("http://127.0.0.1:{port}")).expect("settings");
        let otel = Otel::start(&settings)
            .expect("start")
            .expect("an endpoint is set");
        let subscriber = compose(EnvFilter::new("info"), Some(&otel));
        tracing::subscriber::with_default(subscriber, || {
            tracing::info_span!("adam.run", state = "runnable").in_scope(|| {});
        });
        // The batch task exports on its own timer: a loaded machine gets 30 s, so this tests the
        // composition and not the scheduler.
        let request = tokio::time::timeout(Duration::from_secs(30), received)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        otel.shutdown();
        let text = String::from_utf8_lossy(&request);
        assert!(
            request.windows(15).any(|w| w == b"POST /v1/traces"),
            "the collector got no OTLP/HTTP trace request: {text:?}"
        );
        assert!(
            request.windows(8).any(|w| w == b"adam.run"),
            "the exported request carries no run span: {text:?}"
        );
    }

    /// The whole request: the head and the body its `Content-Length` announces.
    fn read_request(stream: &mut TcpStream) -> Vec<u8> {
        let mut request = Vec::new();
        let mut buf = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => return request,
                Ok(n) => request.extend_from_slice(&buf[..n]),
            }
        }
        let head_end = request
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|at| at + 4)
            .unwrap_or(request.len());
        let head = String::from_utf8_lossy(&request[..head_end]).to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        while request.len() < head_end + length {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => request.extend_from_slice(&buf[..n]),
            }
        }
        request
    }
}
