//! `cargo xtask dev p2-measure`: what a run of 50 commits, each appending a message of 10 KB, costs a database on disk and
//! on the wire.
//!
//! The workload is `counting::measure_transcript_write` (crates/adam-store-testkit/src/counting.rs), which the test
//! `measure_the_transcript_write` of each adapter runs. This job reads the database's own counters before and after it,
//! and prints a table per store. You run it by hand: CI does not.
//!
//!     docker compose up -d --wait postgres mongodb
//!     ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/adam_test \
//!     ADAM_TEST_MONGODB_URI=mongodb://localhost:27017 cargo xtask dev p2-measure
//!
//! A store whose variable is not set is skipped. The sizes are retained bytes, bloat included: on a used database the
//! delta is the measurement, and another writer's bytes count in it. psql and mongosh run in the compose services when
//! they are not on PATH and the address is this machine.
//!
//! Variables: `ADAM_TEST_POSTGRES_URL`, `ADAM_TEST_TABLE_PREFIX` (adam_test_), `ADAM_TEST_MONGODB_URI`,
//! `ADAM_TEST_MONGODB_DB` (adam_test), `ADAM_TEST_MONGO_COLLECTION_PREFIX` (adam_).

use anyhow::{Context, Result, bail};
use clap::ValueEnum;

use crate::afterwards::tail;
use crate::util::{Cmd, env_or, which};

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Stores {
    Both,
    Postgres,
    Mongo,
}

/// A counter: its name, and its value when the database has it.
type Counter = (String, Option<u64>);

pub fn run(stores: Stores) -> Result<()> {
    let postgres = env_or("ADAM_TEST_POSTGRES_URL", "");
    let mongo = env_or("ADAM_TEST_MONGODB_URI", "");
    let mut failed = Vec::new();
    if stores != Stores::Mongo
        && let Err(e) = measure(
            "ADAM_TEST_POSTGRES_URL",
            &postgres,
            "adam-store-postgres",
            postgres_counters,
        )
    {
        failed.push(format!("postgres: {e:#}"));
    }
    if stores != Stores::Postgres
        && let Err(e) = measure(
            "ADAM_TEST_MONGODB_URI",
            &mongo,
            "adam-store-mongodb",
            mongo_counters,
        )
    {
        failed.push(format!("mongo: {e:#}"));
    }
    if !failed.is_empty() {
        bail!("{}", failed.join("\n"));
    }
    Ok(())
}

fn measure(
    var: &str,
    url: &str,
    package: &str,
    counters: fn(&str) -> Result<Vec<Counter>>,
) -> Result<()> {
    if url.is_empty() {
        println!("{package}: skipped ({var} is not set)");
        return Ok(());
    }
    let before = counters(url)?;
    let line = workload(package)?;
    let after = counters(url)?;
    println!("\n{package} at {}\n{}", host(url), table(&before, &after));
    println!("  counting store: {line}");
    Ok(())
}

/// Runs the test, and returns the line it prints. A test that ran and printed none was renamed: nothing was measured.
fn workload(package: &str) -> Result<String> {
    let test = [
        "test",
        "-p",
        package,
        "--test",
        "conformance",
        "measure_the_transcript_write",
    ];
    let cmd = Cmd::new("cargo")
        .args(test)
        .args(["--locked", "--", "--exact", "--nocapture"]);
    eprintln!("{}", cmd.line());
    let out = cmd.capture()?;
    if !out.success() {
        bail!("the workload failed: {}", tail(&out.combined(), 1000));
    }
    let line = out
        .stdout
        .lines()
        .filter_map(|l| l.split_once("p2-measure: "))
        .next_back();
    let (_, line) = line
        .context("no 'p2-measure:' line: is the test still named measure_the_transcript_write?")?;
    Ok(line.into())
}

fn table(before: &[Counter], after: &[Counter]) -> String {
    let row = |name: &str, cells: [String; 3]| {
        let [before, after, delta] = cells;
        format!("  {name:<42} {before:>14} {after:>14} {delta:>14}\n")
    };
    let show = |n: Option<i128>| n.map_or("n/a".into(), |n| n.to_string());
    let mut text = row("bytes", ["before", "after", "delta"].map(String::from));
    let mut grew = false;
    for ((name, before), (_, after)) in before.iter().zip(after) {
        let (before, after) = (before.map(i128::from), after.map(i128::from));
        let delta = before.zip(after).map(|(b, a)| a - b);
        grew |= name.contains("size") && delta.is_some_and(|d| d != 0);
        text += &row(name, [before, after, delta].map(show));
    }
    if !grew {
        text += "  warning: nothing grew: check the prefix and the database\n";
    }
    text.trim_end().into()
}

/// The host in an address `scheme://user:password@host:port/database`.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    host.split(':').next().unwrap_or("")
}

fn database(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let name = rest.split_once('/')?.1.split('?').next()?;
    Some(name).filter(|n| !n.is_empty())
}

/// A prefix goes into a query.
fn prefix(var: &str, default: &str) -> Result<String> {
    let prefix = env_or(var, default);
    if !prefix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        bail!("{var} may have letters, digits and underscores only");
    }
    Ok(prefix)
}

/// The client `tool`: the one on PATH, or the one in this service of the compose stack.
fn client(tool: &str, service: &str, url: &str) -> Result<Cmd> {
    if which(tool) {
        return Ok(Cmd::new(tool));
    }
    if !matches!(host(url), "localhost" | "127.0.0.1") {
        bail!(
            "{tool} is not on PATH, and {} is not the compose stack",
            host(url)
        );
    }
    Ok(Cmd::new("docker").args(["compose", "exec", "-T", service, tool]))
}

fn ask(cmd: Cmd) -> Result<String> {
    let out = cmd.capture()?;
    if !out.success() {
        bail!("cannot query it: {}", tail(out.combined().trim(), 500));
    }
    Ok(out.stdout.trim().into())
}

fn number(text: &str) -> Result<Option<u64>> {
    let parsed = text.trim().parse().map(Some);
    parsed.with_context(|| format!("the database answered '{text}', not a number"))
}

fn postgres_counters(url: &str) -> Result<Vec<Counter>> {
    let prefix = prefix("ADAM_TEST_TABLE_PREFIX", "adam_test_")?;
    let sql = |query: &str| -> Result<String> {
        let cmd = client("psql", "postgres", url)?;
        let cmd = if which("psql") {
            cmd.arg(url)
        } else {
            cmd.args(["-U", "postgres", "-d", database(url).unwrap_or("adam_test")])
        };
        ask(cmd.args(["-AtX", "-q", "-v", "ON_ERROR_STOP=1", "-c", query]))
    };
    let size = |function: &str, table: &str| -> Result<Counter> {
        let bytes = sql(&format!(
            "SELECT coalesce({function}(to_regclass('{prefix}{table}')), 0)"
        ))?;
        Ok((format!("{function}({prefix}{table})"), number(&bytes)?))
    };
    let mut counters = vec![
        size("pg_relation_size", "runs")?,
        size("pg_total_relation_size", "body")?,
        size("pg_relation_size", "journal")?,
        size("pg_total_relation_size", "runs")?,
    ];
    // PostgreSQL has it from 14 on.
    let has_wal = sql("SELECT to_regclass('pg_catalog.pg_stat_wal') IS NOT NULL")? == "t";
    let wal = if has_wal {
        number(&sql("SELECT wal_bytes FROM pg_stat_wal")?)?
    } else {
        None
    };
    counters.push(("pg_stat_wal.wal_bytes".into(), wal));
    Ok(counters)
}

/// The address of a database on the server that `uri` names.
fn mongo_address(uri: &str, database: &str) -> String {
    let base = uri.split('?').next().unwrap_or(uri);
    let after = base.find("://").map_or(0, |at| at + 3);
    let end = base[after..].find('/').map_or(base.len(), |at| after + at);
    format!("{}/{database}", &base[..end])
}

fn mongo_counters(uri: &str) -> Result<Vec<Counter>> {
    let prefix = prefix("ADAM_TEST_MONGO_COLLECTION_PREFIX", "adam_")?;
    let address = mongo_address(uri, &env_or("ADAM_TEST_MONGODB_DB", "adam_test"));
    let eval = |script: &str| -> Result<String> {
        ask(client("mongosh", "mongodb", uri)?.args([&address, "--quiet", "--eval", script]))
    };
    let mut counters = Vec::new();
    // The bytes allocated to a collection: the workload purges its run, so the size of its live documents would be 0.
    for collection in ["runs", "body", "journal"] {
        let name = format!("{prefix}{collection}");
        let bytes = eval(&format!(
            "print(db.getCollectionNames().includes('{name}') ? db.getCollection('{name}').stats().storageSize : 0)"
        ))?;
        counters.push((format!("storageSize({name})"), number(&bytes)?));
    }
    // The counters move when WiredTiger flushes, so it is told to.
    let written = eval(
        "db.adminCommand({ fsync: 1 }); const w = db.serverStatus().wiredTiger; print(w['block-manager']['bytes written'] + ' ' + w.log['log bytes written'])",
    )?;
    let (blocks, log) = written
        .split_once(' ')
        .context("WiredTiger's counters are not two")?;
    counters.push((
        "wiredTiger block-manager bytes written".into(),
        number(blocks)?,
    ));
    counters.push(("wiredTiger log bytes written".into(), number(log)?));
    Ok(counters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_taken_apart() {
        let url = "postgres://me:p@ss@db.example:5432/adam_test?sslmode=disable";
        assert_eq!(
            (host(url), database(url)),
            ("db.example", Some("adam_test"))
        );
        assert_eq!(
            (
                host("mongodb://localhost:27017"),
                database("mongodb://localhost:27017")
            ),
            ("localhost", None)
        );
        for uri in [
            "mongodb://h:1",
            "mongodb://h:1/",
            "mongodb://h:1/other?x=1",
            "mongodb://h:1/?x=1",
        ] {
            assert_eq!(mongo_address(uri, "db"), "mongodb://h:1/db");
        }
    }

    #[test]
    fn a_counter_the_database_does_not_have_is_not_a_zero() {
        let counters = |size, wal| vec![("size".to_string(), Some(size)), ("wal".to_string(), wal)];
        let text = table(&counters(5, None), &counters(12, None));
        assert!(
            text.contains(" 7") && text.contains("n/a") && !text.contains("warning"),
            "{text}"
        );
        let same = table(&counters(5, Some(1)), &counters(5, Some(9)));
        assert!(same.contains("warning: nothing grew"), "{same}");
    }
}
