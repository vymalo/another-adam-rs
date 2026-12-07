//! `adam-agent`: one binary with profiles (ADR 0109, decision 7). `ADAM_PROFILE` picks one at start:
//!
//! - `chat`, the default: serves any agent folder, the A2A server, the workers, or both (`ROLE`);
//! - `coder`: the coder, a coding task in and a verified pull request out ([`adam_coder`]).
//!
//! A setting that belongs only to the other profile stops the process with exit 78, and so does a
//! profile that does not exist. The rest of this page is the `chat` profile.
//!
//! Configuration is an optional file (`--config <path>`, `ADAM_CONFIG`, `/etc/adam/adam.yaml`) under the
//! environment, see [`adam_agent::config`] and ADR 0099; `ADAM_AGENT_DIR` names the folder, and there
//! is no default. SIGTERM (and Ctrl-C) stop accepting connections and let the
//! workers finish the steps they are in before the process exits; a step cut short by a hard kill
//! is picked up by another replica when its lease expires. The work is done by
//! [`adam_agent::serve`].
//!
//! `adam-agent export [...]` serves nothing: it writes the folder's runs as training records
//! ([`adam_agent::export`], ADR 0087) and exits.

use std::future::Future;
use std::process::ExitCode;

use adam_agent::{Config, exit_code};
use adam_config::Settings;
use adam_service::{PROFILE_ENV, Profile, ToolBundle};
use anyhow::Context as _;

/// The process-wide allocator: mimalloc in place of musl's own, which is slow under many threads
/// (ADR 0053 decision 11).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Exit code 0 after a clean shutdown; otherwise the sysexits-style code of the error's root cause
/// ([`adam_agent::exit`]: 78 configuration, 69 dependency unreachable, 71 OS error, 70 internal, 1
/// anything else). The failure is one structured log line, with the whole cause chain, written by
/// the same logger as everything else.
///
/// The profile is chosen first, from the environment: it decides which table of settings the
/// configuration file is read against.
#[tokio::main]
async fn main() -> ExitCode {
    // First, for every profile and before the leaf's key is made (ADR 0109 decision 2): no core file, and no
    // child of this user reads the process's memory or environment. Logged once the logger exists.
    let dumps = adam_service::harden::forbid_dumps();
    // `--config <path>` comes off the command line first, wherever it stands.
    let (flag, args) = match adam_service::settings::take_config_flag(std::env::args_os().skip(1)) {
        Ok(taken) => taken,
        Err(e) => return refuse(&e),
    };
    // Before the profile, the logger and the configuration: a package's `test do` runs
    // `adam-agent --version`, and starting the server there would hang (or exit 78 without
    // `ADAM_AGENT_DIR`). Nor may the environment refuse it: a CI runner sets `GITHUB_API_URL` (a
    // `coder` setting) for every step, and the release's own check of the binary runs there.
    // `config` and `export` answer their own `--help`.
    let subcommand = adam_service::config_cmd::parse(&args).is_some()
        || adam_agent::export::subcommand(args.iter().cloned()).is_some();
    if !subcommand
        && let Some(code) = early_exit(args.iter().filter_map(|a| a.to_str().map(str::to_owned)))
    {
        return code;
    }
    let profiles = [&adam_agent::profile::PROFILE, &adam_coder::profile::PROFILE];
    let env = |name: &str| std::env::var(name).ok();
    let profile = match Profile::select(env(PROFILE_ENV).as_deref(), &profiles) {
        Ok(profile) => profile,
        Err(e) => return refuse(&e),
    };
    // A setting of the other profile is a mistake of the deployment: stop, naming it.
    if let Err(e) = profile.refuse_foreign_settings(&profiles, env) {
        return refuse(&e);
    }
    match profile.tools {
        ToolBundle::Builtin => chat(flag, args, dumps).await,
        ToolBundle::Coder => adam_coder::run_profile(flag, args, dumps).await,
    }
}

/// The `chat` profile as one process: serve the folder `ADAM_AGENT_DIR` names, or write its runs
/// (`export`), or answer `config`.
async fn chat(
    flag: Option<String>,
    args: Vec<std::ffi::OsString>,
    dumps: adam_service::harden::Dumps,
) -> ExitCode {
    // `adam-agent config print|check` reads the configuration and answers; it starts nothing.
    if let Some(parsed) = adam_service::config_cmd::parse(&args) {
        return config_command(parsed, flag.as_deref());
    }
    // `adam-agent export ...` writes records to standard output, so its log goes to standard error.
    let export = adam_agent::export::subcommand(args.iter().cloned());

    // The configuration file is read before the logger and the traces, because it can set both
    // (`log.filter`, `otel.*`). A problem with it is printed plainly: nothing is known to be secret
    // yet, and none of its lines carries a value (ADR 0099).
    let settings = match adam_service::settings::load(adam_agent::config::keys(), flag.as_deref()) {
        Ok(settings) => settings,
        Err(e) => return refuse(&e),
    };

    // `RUST_LOG` (or `log.filter`) when set, else `info` with the MCP client library quiet
    // (`adam_service::logging`). `adam-agent export` writes its records to standard output, so its
    // log goes to standard error, and a short offline command exports no traces; serving gets the
    // OTel layer when `OTEL_EXPORTER_OTLP_ENDPOINT` (or `otel.endpoint`) is set, and nothing is
    // built when it is not.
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

    // Done first thing in `main`: a same-user child (an MCP server's command) cannot read this process's
    // `/proc/<pid>/environ` or its memory, where the model key, the database URL and the leaf's key are.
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
        table: adam_agent::config::keys(),
        schema_url: adam_agent::config::SCHEMA_URL,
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

/// The process's work, once the logger and the hardening are in place.
async fn run(settings: &Settings) -> ExitCode {
    adam_service::settings::log_in_force(settings, adam_agent::config::keys());
    // Its errors name variables, never their values.
    let config = match Config::from_settings(settings).context("reading the configuration") {
        Ok(config) => config,
        Err(e) => return fail(&e),
    };
    tracing::info!(config = ?config, "starting adam-agent");
    match adam_agent::serve(config, shutdown_signal()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&anyhow::Error::from(e)),
    }
}

/// `adam-agent export`: 0 when the records are written, 64 for a wrong command line, otherwise
/// the code of the error, as for serving.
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
        Ok(Command::Export(args)) => {
            match adam_agent::export::run_with(&args, adam_service::settings::lookup(settings, &[]))
                .await
            {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => fail(&anyhow::Error::from(e)),
            }
        }
    }
}

/// What a bare invocation with `--version` or `--help` answers, before any configuration is read:
/// a package's `test do` runs `adam-agent --version`, and starting the server there would hang (or
/// exit 78 without `ADAM_AGENT_DIR`). Any other argument is ignored, as it always was.
fn early_exit(args: impl Iterator<Item = String>) -> Option<ExitCode> {
    for arg in args {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("adam-agent {}", env!("CARGO_PKG_VERSION"));
                return Some(ExitCode::SUCCESS);
            }
            "--help" | "-h" => {
                println!("{}", USAGE);
                return Some(ExitCode::SUCCESS);
            }
            _ => {}
        }
    }
    None
}

/// What `--help` prints: the binary, its version, and the configuration it reads (the page that
/// documents every variable is linked, not copied).
const USAGE: &str = concat!(
    "adam-agent ",
    env!("CARGO_PKG_VERSION"),
    "\n",
    "Serves any agent folder: the A2A server, the workers, or both (`ROLE`).\n",
    "\n",
    "Configuration comes from an optional file (`--config <path>`, else `ADAM_CONFIG`, else\n",
    "`/etc/adam/adam.yaml` when it exists) and the environment, which wins: `ADAM_AGENT_DIR` names\n",
    "the folder, `DATABASE_URL` the run store. Every variable\n",
    "and its key is documented at https://github.com/vymalo/another-adam-rs/blob/main/docs/reference/environment.md\n",
    "\n",
    "Commands:\n",
    "  config         Print or check the configuration in force (`adam-agent config --help`).\n",
    "  export         Write the folder's runs as training records (`adam-agent export --help`).\n",
    "\n",
    "Options:\n",
    "      --config <path>  The configuration file (YAML or JSON).\n",
    "  -h, --help     Print this help and exit.\n",
    "  -V, --version  Print the version and exit.\n",
);

/// Log `e` once, chain included, and turn it into the process's exit code.
fn fail(e: &anyhow::Error) -> ExitCode {
    let code = exit_code(e.as_ref());
    tracing::error!(error = %format!("{e:#}"), code, "adam-agent failed");
    ExitCode::from(code)
}

/// Resolves on SIGTERM or Ctrl-C.
///
/// The handlers are installed when this function is called, not when the future is first polled:
/// `serve` polls it only after connecting to Postgres, and a SIGTERM during startup must not kill
/// the process by default action.
fn shutdown_signal() -> impl Future<Output = ()> + Send {
    #[cfg(unix)]
    let term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
    async move {
        #[cfg(unix)]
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
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    }
}
