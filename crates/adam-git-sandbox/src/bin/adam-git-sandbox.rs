//! `adam-git-sandbox`: the server that runs the coder's local `git` where no secret is readable.
//!
//! Configuration is read from the environment, see [`adam_git_sandbox::config`]. SIGTERM (on Windows Ctrl-C, Ctrl-Break,
//! console close, logoff and shutdown) and Ctrl-C stop it: the commands that still run are killed, the socket is removed.

use std::future::Future;
use std::process::ExitCode;

use adam_git_sandbox::{Config, SandboxError, Server, exit_code};
use tracing_subscriber::EnvFilter;

/// The process-wide allocator: mimalloc in place of musl's own, which is slow under many threads
/// (ADR 0053 decision 11).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Exit code 0 after a clean shutdown; otherwise the sysexits-style code of the error
/// ([`adam_git_sandbox::exit_code`]: 78 configuration, 71 the socket cannot be made). The failure is
/// one structured log line, with the whole cause chain.
#[tokio::main]
async fn main() -> ExitCode {
    // `RUST_LOG` when set, else `info`. The OTel layer joins it when
    // `OTEL_EXPORTER_OTLP_ENDPOINT` is set, and nothing is built when it is not.
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let telemetry = adam_otel::init(filter);

    let code = run().await;
    // Flush the batch queue before the process exits, so the spans of the last runs are not lost.
    if let Some(otel) = telemetry {
        otel.shutdown();
    }
    code
}

/// The process's work, once the logger is in place.
async fn run() -> ExitCode {
    let config = match Config::from_env().map_err(SandboxError::Config) {
        Ok(config) => config,
        Err(e) => return fail(&e),
    };
    let server = match Server::bind(&config) {
        Ok(server) => server,
        Err(e) => return fail(&e),
    };
    server.serve(shutdown_signal()).await;
    ExitCode::SUCCESS
}

/// Log `e` once, chain included, and turn it into the process's exit code.
fn fail(e: &SandboxError) -> ExitCode {
    let code = exit_code(e);
    tracing::error!(error = %adam_error::report(e), code, "adam-git-sandbox failed");
    ExitCode::from(code)
}

/// Resolves on SIGTERM or Ctrl-C.
///
/// The handler is installed when this function is called, not when the future is first polled:
/// a SIGTERM before the first poll must not kill the process by default action.
#[cfg(unix)]
fn shutdown_signal() -> impl Future<Output = ()> + Send {
    let term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
    async move {
        match term {
            Ok(mut term) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "cannot install the SIGTERM handler; Ctrl-C only");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
}

/// Resolves on Ctrl-C, Ctrl-Break, console close, logoff or system shutdown. Windows has no SIGTERM:
/// the console events stand for it. For the last three the system ends the process a few seconds
/// after the handler returns, and `tokio` holds the handler until the process exits itself.
#[cfg(windows)]
fn shutdown_signal() -> impl Future<Output = ()> + Send {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
    let handlers = (|| {
        Ok::<_, std::io::Error>((
            ctrl_c()?,
            ctrl_break()?,
            ctrl_close()?,
            ctrl_logoff()?,
            ctrl_shutdown()?,
        ))
    })();
    async move {
        match handlers {
            Ok((mut c, mut b, mut close, mut logoff, mut shutdown)) => {
                tokio::select! {
                    _ = c.recv() => {}
                    _ = b.recv() => {}
                    _ = close.recv() => {}
                    _ = logoff.recv() => {}
                    _ = shutdown.recv() => {}
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "cannot install the console handlers; Ctrl-C only");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
}
