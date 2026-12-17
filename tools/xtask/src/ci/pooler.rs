//! The Postgres store behind PgBouncer in transaction mode (ADR 0092): starts PgBouncer in front of
//! the server named by `ADAM_TEST_POSTGRES_URL`, then runs `crates/adam-store-postgres/tests/pooler.rs`
//! through it. CI calls this job (`postgres-pooler`); run it locally the same way.
//!
//! Needs: the server's URL in `ADAM_TEST_POSTGRES_URL` (host and port are read from it), and PgBouncer
//! 1.21 or later on `PATH` (`apt-get install pgbouncer`). `max_prepared_statements` arrived in 1.21 and
//! the store prepares its statements.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{Cmd, TempDir, which};

/// The parts of `postgres://user:password@host:port/db` the pooler needs.
#[derive(Debug, PartialEq)]
pub struct Target {
    pub host: String,
    pub port: String,
    pub db: String,
    /// `user[:password]`, or `postgres` when the URL has none.
    pub cred: String,
    pub user: String,
    pub password: String,
}

/// Reads the URL the way the script did: split at the first `@`, the first `/` after it, the last `/`
/// and the first `?`; a missing port is 5432 and a missing user is `postgres`.
pub fn parse(url: &str) -> Target {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let hostport = rest.split_once('@').map_or(rest, |(_, r)| r);
    let hostport = hostport.split('/').next().unwrap_or(hostport);
    let (host, port) = match hostport.split_once(':') {
        Some((h, p)) => (h, p),
        None => (hostport, "5432"),
    };
    let db = rest.rsplit('/').next().unwrap_or("");
    let db = db.split('?').next().unwrap_or(db);
    let cred = rest.split_once('@').map_or("postgres", |(c, _)| c);
    let (user, password) = cred.split_once(':').unwrap_or((cred, ""));
    Target {
        host: host.into(),
        port: port.into(),
        db: db.into(),
        cred: cred.into(),
        user: user.into(),
        password: password.into(),
    }
}

/// The `major.minor` of `pgbouncer --version` output.
pub fn version_of(out: &str) -> Option<(u32, u32)> {
    let re = Regex::new(r"^PgBouncer ([0-9]+)\.([0-9]+)").expect("fixed");
    out.lines()
        .find_map(|l| re.captures(l))
        .and_then(|c| Some((c[1].parse().ok()?, c[2].parse().ok()?)))
}

fn config(dir: &str, t: &Target, listen_port: &str) -> String {
    format!(
        "[databases]\n* = host={} port={}\n[pgbouncer]\nlisten_addr = 127.0.0.1\nlisten_port = {listen_port}\nauth_type = trust\nauth_file = {dir}/userlist.txt\npool_mode = transaction\nmax_prepared_statements = 200\nmax_client_conn = 1000\ndefault_pool_size = 5\nmax_db_connections = 40\nunix_socket_dir =\nlogfile = {dir}/pgbouncer.log\npidfile = {dir}/pgbouncer.pid\n",
        t.host, t.port
    )
}

/// Stops the PgBouncer it started when it goes out of scope.
struct Daemon(PathBuf);

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Ok(pid) = std::fs::read_to_string(&self.0) {
            let _ = std::process::Command::new("kill").arg(pid.trim()).status();
        }
    }
}

pub fn run() -> Result<()> {
    let Some(url) = std::env::var("ADAM_TEST_POSTGRES_URL")
        .ok()
        .filter(|v| !v.is_empty())
    else {
        bail!("ADAM_TEST_POSTGRES_URL: set ADAM_TEST_POSTGRES_URL to the server itself");
    };
    let listen_port = std::env::var("POOLER_PORT")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "6432".into());
    if !which("pgbouncer") {
        bail!("pgbouncer is not installed (apt-get install pgbouncer)");
    }
    let out = Cmd::new("pgbouncer")
        .arg("--version")
        .output_quiet()
        .unwrap_or_default();
    let version = version_of(&out);
    let shown = version.map_or("unknown".to_string(), |(a, b)| format!("{a}.{b}"));
    println!("PgBouncer {shown}");
    if !version.is_some_and(|v| v >= (1, 21)) {
        bail!("PgBouncer {shown} is older than 1.21");
    }

    // postgres://user:password@host:port/db: clients reach the pooler on trust, and the pooler logs in
    // to the server with the password from the URL, which it reads from its auth file. With an empty
    // password there, a server that asks for one (CI's, by scram-sha-256) refuses every backend login.
    let t = parse(&url);
    let tmp = TempDir::new("pooler")?;
    let dir = tmp.path().to_string_lossy().into_owned();
    std::fs::write(
        tmp.path().join("userlist.txt"),
        format!("\"{}\" \"{}\"\n", t.user, t.password),
    )?;
    std::fs::write(
        tmp.path().join("pgbouncer.ini"),
        config(&dir, &t, &listen_port),
    )?;
    let _daemon = Daemon(tmp.path().join("pgbouncer.pid"));
    Cmd::new("pgbouncer")
        .arg("-d")
        .arg(tmp.path().join("pgbouncer.ini"))
        .run()?;
    let mut ready = false;
    for _ in 0..30 {
        if Cmd::new("pg_isready")
            .args(["-h", "127.0.0.1", "-p", &listen_port])
            .output_quiet()
            .is_some()
        {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if !ready {
        if let Ok(log) = std::fs::read_to_string(tmp.path().join("pgbouncer.log")) {
            eprintln!("{log}");
        }
        bail!("PgBouncer did not start");
    }

    // The same server, by the pooler: user and database as in the direct URL.
    Cmd::new("cargo")
        .env(
            "ADAM_TEST_POOLER_URL",
            format!("postgres://{}@127.0.0.1:{listen_port}/{}", t.cred, t.db),
        )
        .env("ADAM_TEST_REQUIRE_DB", "1")
        .args([
            "test",
            "-p",
            "adam-store-postgres",
            "--locked",
            "--test",
            "pooler",
        ])
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_url_is_split() {
        let t = parse("postgres://u:p@db.example:6000/adam_test?sslmode=disable");
        assert_eq!(
            t,
            Target {
                host: "db.example".into(),
                port: "6000".into(),
                db: "adam_test".into(),
                cred: "u:p".into(),
                user: "u".into(),
                password: "p".into(),
            }
        );
    }

    #[test]
    fn a_url_without_a_port_or_user_gets_the_defaults() {
        let t = parse("postgres://127.0.0.1/adam");
        assert_eq!(
            (t.host.as_str(), t.port.as_str(), t.cred.as_str()),
            ("127.0.0.1", "5432", "postgres")
        );
        assert_eq!(t.password, "");
        let t = parse("postgres://u@h:1/d");
        assert_eq!((t.user.as_str(), t.password.as_str()), ("u", ""));
    }

    #[test]
    fn the_version_is_read_from_the_first_line() {
        assert_eq!(version_of("PgBouncer 1.21.0\nBuilt on x\n"), Some((1, 21)));
        assert_eq!(version_of("PgBouncer 1.9.0"), Some((1, 9)));
        assert!(version_of("PgBouncer 1.9.0") < Some((1, 21)));
        assert_eq!(version_of("nope"), None);
    }

    #[test]
    fn the_config_points_at_the_server_and_the_temp_dir() {
        let t = parse("postgres://u:p@h:5/d");
        let c = config("/t", &t, "6432");
        assert!(c.contains("* = host=h port=5\n"));
        assert!(c.contains("auth_file = /t/userlist.txt\n"));
        assert!(c.contains("pool_mode = transaction\n"));
    }
}
