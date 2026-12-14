//! The `coder` profile of `adam-agent` as one process: the A2A server, the workers, or both (`ROLE`).
//!
//! `adam-agent` runs this when `ADAM_PROFILE=coder` (ADR 0109, decision 7): [`run_profile`] takes over
//! once the binary has read `--config` and the profile. Configuration is an optional file (`--config
//! <path>`, `ADAM_CONFIG`, `/etc/adam/adam.yaml`) under the environment, see [`crate::config`] and
//! ADR 0099. SIGTERM (and Ctrl-C) stop accepting connections and let the workers finish the steps
//! they are in before the process exits; a step cut short by a hard kill is picked up by another
//! replica when its lease expires. The work is done by [`crate::serve`].
//!
//! `adam-agent export [...]` with the coder profile serves nothing: it writes the coder's runs as
//! training records ([`crate::export`], ADR 0087) and exits.

use std::future::Future;
use std::process::ExitCode;

use crate::{Config, Redactor, RedactorFromConfig, exit_code};
use adam_config::Settings;
use anyhow::Context as _;

/// Exit code 0 after a clean shutdown; otherwise the sysexits-style code of the error's root cause
/// ([`crate::exit`]: 78 configuration, 69 dependency unreachable, 71 OS error, 70 internal, 1
/// anything else). The failure is one structured log line, with the whole cause chain and none of
/// the process's secrets, written by the same logger as everything else.
///
/// `flag` is the `--config` path and `args` the other arguments, as `adam-agent` took them off the
/// command line. `dumps` is what `adam-agent` made of the dump setting, first thing in `main`.
pub async fn run_profile(
    flag: Option<String>,
    args: Vec<std::ffi::OsString>,
    dumps: adam_service::harden::Dumps,
) -> ExitCode {
    // `adam-agent config print|check` reads the configuration and answers; it starts nothing.
    if let Some(parsed) = adam_service::config_cmd::parse(&args) {
        return config_command(parsed, flag.as_deref());
    }
    // The configuration file is read first, before the logger and the traces, because it can set
    // both (`log.filter`, `otel.*`). A problem with it is printed plainly: nothing is known to be
    // secret yet and none of its lines carries a value (ADR 0099).
    let settings = match adam_service::settings::load(crate::config::keys(), flag.as_deref()) {
        Ok(settings) => settings,
        Err(e) => return refuse(&e),
    };
    // `adam-agent export ...` writes records to standard output, so its log goes to standard error.
    let export = crate::export::subcommand(args.iter().cloned());
    // `RUST_LOG` (or `log.filter`) when set, else `info` with the MCP client library quiet
    // (`adam_service::logging`). A short offline command exports no traces, and its records are on
    // standard output; serving gets the OTel layer when `OTEL_EXPORTER_OTLP_ENDPOINT` (or
    // `otel.endpoint`) is set, and nothing is built when it is not.
    let filter = adam_service::logging::env_filter_from(|name| settings.get(name));
    let telemetry = match export {
        Some(_) => {
            tracing_subscriber::fmt()
                .json()
                .with_env_filter(filter)
                .with_writer(std::io::stderr)
                .init();
            None
        }
        None => adam_otel::init_with(
            filter,
            adam_otel::Settings::from_lookup(|name| settings.get(name)),
        ),
    };

    // Done first thing in `adam-agent`'s `main`; said now that the logger exists.
    dumps.log();

    if let Some(args) = export {
        return export_runs(args, &settings).await;
    }

    let code = run(&settings).await;
    // Flush the batch queue before the process exits, so the spans of the last runs are not lost.
    if let Some(otel) = telemetry {
        otel.shutdown();
    }
    code
}

/// A problem with the command line or the configuration file, plainly on standard error (the
/// logger does not exist yet): exit 78.
fn refuse(e: &adam_service::ConfigError) -> ExitCode {
    eprintln!("adam-agent: {e}");
    ExitCode::from(adam_service::EX_CONFIG)
}

/// `adam-agent config ...` (ADR 0099): the configuration in force, or whether it is valid.
fn config_command(
    parsed: Result<adam_service::config_cmd::Command, String>,
    flag: Option<&str>,
) -> ExitCode {
    use adam_service::config_cmd::{Tool, run, usage_error};
    let tool = Tool {
        name: "adam-agent",
        table: crate::config::keys(),
        schema_url: crate::config::SCHEMA_URL,
    };
    let code = match parsed {
        Err(problem) => usage_error(&mut std::io::stderr(), tool.name, &problem),
        Ok(command) => run(
            &tool,
            &command,
            flag,
            &adam_config::ProcessEnv,
            &|settings| Config::from_settings(settings).map(drop),
            &mut std::io::stdout(),
            &mut std::io::stderr(),
        ),
    };
    ExitCode::from(code)
}

/// The lookup the parsers read through: the file, the environment and the defaults, and the
/// environment alone for what has no key (the removed variables, the deprecated aliases).
fn lookup(settings: &Settings) -> impl Fn(&str) -> Option<String> + Copy + '_ {
    adam_service::settings::lookup(settings, crate::config::ENV_ONLY)
}

/// The process's work, once the logger and the hardening are in place.
async fn run(settings: &Settings) -> ExitCode {
    adam_service::settings::log_in_force(settings, crate::config::keys());
    // Nothing is known to be secret until the configuration is read; its errors name variables,
    // never their values.
    let config = match Config::from_settings(settings).context("reading the configuration") {
        Ok(config) => config,
        Err(e) => return fail(&e, &Redactor::default()),
    };
    let redactor = Redactor::from_config(&config);
    tracing::info!(config = ?config, "starting adam-agent");
    match crate::serve(config, shutdown_signal()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e, &redactor),
    }
}

/// `adam-agent export`: 0 when the records are written, 64 for a wrong command line, otherwise
/// the code of the error, as for serving. A failure's chain is scrubbed of the database's password.
async fn export_runs(args: Vec<std::ffi::OsString>, settings: &Settings) -> ExitCode {
    use adam_service::export::{Command, EX_USAGE, parse_args, usage};
    match parse_args(args) {
        Ok(Command::Help) => {
            println!("{}", usage("adam-agent"));
            ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!(error = %e, code = EX_USAGE, usage = %usage("adam-agent"), "adam-agent export: wrong command line");
            ExitCode::from(EX_USAGE)
        }
        Ok(Command::Export(args)) => match crate::export::run_with(&args, lookup(settings)).await {
            Ok(_) => ExitCode::SUCCESS,
            Err(e) => {
                let redactor = Config::from_settings(settings)
                    .map(|config| Redactor::from_config(&config))
                    .unwrap_or_default();
                fail(&e, &redactor)
            }
        },
    }
}

/// Log `e` once, chain included, and turn it into the process's exit code.
fn fail(e: &anyhow::Error, redactor: &Redactor) -> ExitCode {
    let code = exit_code(e);
    let chain = redactor.scrub_string(format!("{e:#}"));
    tracing::error!(error = %chain, code, "adam-agent failed");
    ExitCode::from(code)
}

/// Resolves on SIGTERM or Ctrl-C; on Windows on Ctrl-C, Ctrl-Break, console close, logoff or
/// system shutdown.
///
/// The handlers are installed when this function is called, not when the
/// future is first polled: `serve` polls it only after connecting to Postgres,
/// and a signal during startup must not kill the process by default action.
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

/// Windows has no SIGTERM. The console events stand for it: Ctrl-C, Ctrl-Break, closing the
/// console window, logoff and shutdown. For the last three the system ends the process a few
/// seconds after the handler returns, and `tokio` holds the handler until the process exits
/// itself, so the drain has that long.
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
