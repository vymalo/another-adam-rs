//! ADR 0095, T5: run the stronger tests (property and race suites, behind the `stronger` cargo
//! feature) of every store crate that has them, against the databases named by the `ADAM_TEST_*`
//! variables.
//!
//! Needs: cargo and cargo-nextest, and the databases of docs/how-to/testing.md
//! (`docker compose up -d --wait`): `ADAM_TEST_POSTGRES_URL`, `ADAM_TEST_MONGODB_URI`,
//! `ADAM_TEST_REDIS_URL` (sqlite and the memory store need nothing). `budgets` also needs the
//! PostgreSQL started with `-c shared_preload_libraries=pg_stat_statements`. `faults` also needs
//! toxiproxy and the databases' own containers, which the tests kill and start (never a shared
//! database): `ADAM_TEST_TOXIPROXY_URL`, `ADAM_TEST_POSTGRES_CONTAINER`,
//! `ADAM_TEST_MONGODB_CONTAINER`, and, when toxiproxy does not see the databases at the address the
//! tests use, `ADAM_TEST_POSTGRES_UPSTREAM` and `ADAM_TEST_MONGODB_UPSTREAM` (`host:port` as
//! toxiproxy sees them); `ADAM_TEST_POSTGRES_PROXY_PORT` / `ADAM_TEST_MONGODB_PROXY_PORT` (15432,
//! 17017) are where the proxies listen. `--only faults` sets `ADAM_TEST_REQUIRE_TOXIPROXY=1`: a
//! missing piece fails, never skips. A selected adapter whose variable is unset FAILS
//! (`ADAM_TEST_REQUIRE_DB=1` is set here, as in CI): a run that skipped is not a run. Unselect it
//! with `--only`. The budgets run SKIPS (with a message) when `pg_stat_statements` is not loaded,
//! unless `--only budgets` names it: then `ADAM_TEST_REQUIRE_PG_STAT=1` is set and the run fails.
//!
//! Environment (all optional, each overrides the mode): `ADAM_TEST_SEED` (unset: this job picks one
//! and prints it; a failure is replayed with the printed line), `ADAM_TEST_CASES` (sequences per
//! property), `ADAM_TEST_MAX_OPS` (operations per sequence), `ADAM_TEST_RACE_ROUNDS` and
//! `ADAM_TEST_RACE_WORKERS` (the race load; the race cases of the conformance suites take it too,
//! ADR 0095, T7), `ADAM_TEST_BUDGETS` (`statements` or `all`), `ADAM_B1_N` (the timed calls),
//! `CARGO_TOOLCHAIN` (a `+toolchain` for cargo, e.g. `+1.100.1`).
//!
//! Exit status: that of nextest (non-zero when any case failed), 2 for a bad argument.

use anyhow::Result;
use clap::{Args, ValueEnum};

use crate::util::Cmd;

/// Beside the `stronger_` targets, the conformance races (ADR 0095, T7: the six race cases of
/// `store_conformance!` and the `sixteen_writers_*` cases of the memory ports): they take the same
/// `ADAM_TEST_RACE_*` load, so the mode scales them too.
const CONFORMANCE_RACES: &str = "concurrent_commits_single_winner|journal_concurrent_writers_agree|claim_is_exclusive_under_concurrency|pinned_claims_are_exclusive_and_stable_under_concurrency|conversation_race_single_winner|push_claim_is_exclusive_under_concurrency|sixteen_writers_share_one";

/// The wire faults and the kills need a proxy and containers of their own: they run when `faults`
/// is named, and never with the other suites (the others share their databases; these cut and
/// restart one).
const WIRE: &str = "binary(=stronger_proxy_faults) | binary(=stronger_kills)";

#[derive(Clone, Copy, PartialEq, Eq, Debug, ValueEnum)]
pub enum Adapter {
    Memory,
    Sqlite,
    Postgres,
    Mongodb,
    Redis,
    Budgets,
    Faults,
}

impl Adapter {
    fn name(self) -> &'static str {
        match self {
            Adapter::Memory => "memory",
            Adapter::Sqlite => "sqlite",
            Adapter::Postgres => "postgres",
            Adapter::Mongodb => "mongodb",
            Adapter::Redis => "redis",
            Adapter::Budgets => "budgets",
            Adapter::Faults => "faults",
        }
    }

    /// `memory` is the in-process stores and references, with the in-folder L1 (the memory ports'
    /// models and races, ADR 0095 T6); `postgres`, `mongodb` and `redis` run their L2 `Memory`
    /// adapter's model and 32-writer races too. `budgets` is the performance gate of the PostgreSQL
    /// store (ADR 0095, T4). `faults` is the wire faults and kills (ADR 0095, T3b): never in the
    /// default selection.
    fn crates(self) -> &'static [&'static str] {
        match self {
            Adapter::Memory => &["adam-store-testkit", "adam-memory-testkit", "adam-memory"],
            Adapter::Redis => &["adam-memory-redis"],
            Adapter::Budgets => &["adam-store-postgres"],
            Adapter::Faults => &["adam-store-postgres", "adam-store-mongodb"],
            Adapter::Sqlite => &["adam-store-sqlite"],
            Adapter::Postgres => &["adam-store-postgres"],
            Adapter::Mongodb => &["adam-store-mongodb"],
        }
    }
}

const DEFAULT_ONLY: [Adapter; 6] = [
    Adapter::Memory,
    Adapter::Sqlite,
    Adapter::Postgres,
    Adapter::Mongodb,
    Adapter::Redis,
    Adapter::Budgets,
];

#[derive(Args)]
pub struct Opts {
    /// (default) 256 sequences of up to 20 operations, 20 race rounds: the local run before a pull request
    #[arg(long, overrides_with_all = ["full", "deep"])]
    quick: bool,
    /// The counts `main` runs: 4096 sequences of up to 80 operations, 200 race rounds
    #[arg(long, overrides_with_all = ["quick", "deep"])]
    full: bool,
    /// The nightly run: 8192 sequences of up to 120 operations, 600 race rounds, 32 fault scripts of up to 60 operations, 2048 cases per skew profile
    #[arg(long, overrides_with_all = ["quick", "full"])]
    deep: bool,
    /// Run one adapter (repeatable); the default is all but `faults`
    #[arg(long, value_enum)]
    only: Vec<Adapter>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Quick,
    Full,
    Deep,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Quick => "quick",
            Mode::Full => "full",
            Mode::Deep => "deep",
        }
    }
}

/// What the run does: the variables it sets for nextest, the cargo arguments, and the two lines it
/// prints first.
#[derive(Debug, PartialEq)]
struct Plan {
    envs: Vec<(String, String)>,
    cargo_args: Vec<String>,
    banner: String,
    replay: String,
}

/// `${NAME:-default}`: an unset or empty variable takes the default.
fn or_default(env: &dyn Fn(&str) -> Option<String>, name: &str, default: &str) -> String {
    env(name)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn plan(mode: Mode, only: &[Adapter], env: &dyn Fn(&str) -> Option<String>, now_secs: u64) -> Plan {
    let (cases, max_ops, rounds, budgets) = match mode {
        Mode::Quick => ("256", "20", "20", "statements"),
        Mode::Full => ("4096", "80", "200", "all"),
        Mode::Deep => ("8192", "120", "600", "all"),
    };
    let mut envs: Vec<(String, String)> = Vec::new();
    let mut set = |name: &str, value: String| envs.push((name.to_string(), value));
    // The nightly run: about three times --full. The fault sweep and the skew profiles are capped by
    // their own variables (each script costs two runs per store call; six skew profiles), so --deep
    // raises those caps too.
    if mode == Mode::Deep {
        set(
            "ADAM_TEST_FAULT_SCRIPTS",
            or_default(env, "ADAM_TEST_FAULT_SCRIPTS", "32"),
        );
        set(
            "ADAM_TEST_FAULT_MAX_OPS",
            or_default(env, "ADAM_TEST_FAULT_MAX_OPS", "60"),
        );
        set(
            "ADAM_TEST_SKEW_CASES",
            or_default(env, "ADAM_TEST_SKEW_CASES", "2048"),
        );
    }
    let cases = or_default(env, "ADAM_TEST_CASES", cases);
    let max_ops = or_default(env, "ADAM_TEST_MAX_OPS", max_ops);
    let rounds = or_default(env, "ADAM_TEST_RACE_ROUNDS", rounds);
    // One seed for every adapter, printed first, so a red run can be replayed.
    let seed = or_default(
        env,
        "ADAM_TEST_SEED",
        &(now_secs % 1_000_000_000).to_string(),
    );
    set(
        "ADAM_TEST_BUDGETS",
        or_default(env, "ADAM_TEST_BUDGETS", budgets),
    );
    set("ADAM_TEST_CASES", cases.clone());
    set("ADAM_TEST_MAX_OPS", max_ops.clone());
    set("ADAM_TEST_RACE_ROUNDS", rounds.clone());
    set("ADAM_TEST_SEED", seed.clone());
    set("ADAM_TEST_REQUIRE_DB", "1".to_string());
    // `faults` is never run by accident: the tests kill the database's container and need the proxy.
    if only.contains(&Adapter::Faults) {
        set("ADAM_TEST_REQUIRE_TOXIPROXY", "1".to_string());
    }
    // `budgets` named on the command line must run; in the default selection it may skip.
    if only.contains(&Adapter::Budgets) {
        set("ADAM_TEST_REQUIRE_PG_STAT", "1".to_string());
    }

    let selected: Vec<Adapter> = if only.is_empty() {
        DEFAULT_ONLY.to_vec()
    } else {
        only.to_vec()
    };
    let mut pkgs: Vec<&str> = Vec::new();
    let mut features: Vec<String> = Vec::new();
    for a in &selected {
        for krate in a.crates() {
            if !pkgs.contains(krate) {
                pkgs.push(krate);
                features.push(format!("{krate}/stronger"));
            }
        }
        // The budgets measure the memory's calls too (the `memory` feature of the PostgreSQL store).
        if *a == Adapter::Budgets {
            features.push("adam-store-postgres/memory".to_string());
        }
    }
    let has = |a: Adapter| selected.contains(&a);

    let mut filter = format!("(binary(~stronger_) | test(/{CONFORMANCE_RACES}/))");
    // The budgets target runs only when `budgets` is selected: `--only postgres` is the property,
    // race and fault suites.
    if !has(Adapter::Budgets) {
        filter.push_str(" & !binary(=stronger_budgets)");
    }
    // `--only budgets` is the performance gate alone, not the PostgreSQL suites with it.
    if selected == [Adapter::Budgets] {
        filter = "binary(=stronger_budgets)".to_string();
    }
    if has(Adapter::Faults) {
        if selected == [Adapter::Faults] {
            filter = WIRE.to_string();
        } else {
            filter = format!("({filter}) | ({WIRE})");
        }
    } else {
        filter = format!("({filter}) & !({WIRE})");
    }
    // The pooler suite (`adam-store-postgres::pooler`, ADR 0092) is not this run's: it needs
    // PgBouncer in front of the server, which `cargo xtask ci pooler` starts and `ci.yml`'s
    // `postgres-pooler` job runs, and its race cases carry the conformance names the filter above
    // selects. A run here would fail on `ADAM_TEST_POOLER_URL` under `ADAM_TEST_REQUIRE_DB=1`.
    filter.push_str(" & !binary_id(adam-store-postgres::pooler)");

    // `--deep` runs three times the work of `--full`: its nextest profile (`.config/nextest.toml`)
    // allows a test an hour, not 20 minutes.
    let profile = if mode == Mode::Deep {
        "stronger-deep"
    } else {
        "stronger"
    };
    let mut cargo_args: Vec<String> = ["nextest", "run", "--profile", profile, "--locked"]
        .map(String::from)
        .to_vec();
    for p in &pkgs {
        cargo_args.push("-p".into());
        cargo_args.push((*p).into());
    }
    cargo_args.push("--features".into());
    cargo_args.push(features.join(","));
    cargo_args.push("-E".into());
    cargo_args.push(filter);

    let names: Vec<&str> = selected.iter().map(|a| a.name()).collect();
    let only_flags: String = selected
        .iter()
        .map(|a| format!(" --only {}", a.name()))
        .collect();
    Plan {
        envs,
        cargo_args,
        banner: format!(
            "stronger-tests: mode={} seed={seed} cases={cases} max_ops={max_ops} race_rounds={rounds} adapters={}",
            mode.name(),
            names.join(" ")
        ),
        replay: format!(
            "stronger-tests: replay with ADAM_TEST_SEED={seed} cargo xtask ci stronger --{}{only_flags}",
            mode.name()
        ),
    }
}

fn mode_of(o: &Opts) -> Mode {
    if o.deep {
        Mode::Deep
    } else if o.full {
        Mode::Full
    } else {
        Mode::Quick
    }
}

pub fn run(opts: Opts) -> Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let plan = plan(mode_of(&opts), &opts.only, &|n| std::env::var(n).ok(), now);
    println!("{}", plan.banner);
    println!("{}", plan.replay);
    let toolchain = std::env::var("CARGO_TOOLCHAIN").unwrap_or_default();
    let mut cmd = Cmd::new("cargo");
    if !toolchain.is_empty() {
        cmd = cmd.arg(toolchain);
    }
    cmd = cmd.args(&plan.cargo_args);
    for (k, v) in &plan.envs {
        cmd = cmd.env(k, v);
    }
    let code = cmd.exit_code()?;
    if code != 0 {
        std::process::exit(if code < 0 { 1 } else { code });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn get<'a>(p: &'a Plan, name: &str) -> Option<&'a str> {
        p.envs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn arg_after<'a>(p: &'a Plan, flag: &str) -> &'a str {
        let i = p.cargo_args.iter().position(|a| a == flag).unwrap();
        &p.cargo_args[i + 1]
    }

    #[test]
    fn the_default_run_is_quick_over_every_adapter_but_faults() {
        let p = plan(Mode::Quick, &[], &no_env, 1_234_567_890_123);
        assert_eq!(get(&p, "ADAM_TEST_CASES"), Some("256"));
        assert_eq!(get(&p, "ADAM_TEST_MAX_OPS"), Some("20"));
        assert_eq!(get(&p, "ADAM_TEST_RACE_ROUNDS"), Some("20"));
        assert_eq!(get(&p, "ADAM_TEST_BUDGETS"), Some("statements"));
        assert_eq!(get(&p, "ADAM_TEST_REQUIRE_DB"), Some("1"));
        // The seed is the clock modulo a billion.
        assert_eq!(get(&p, "ADAM_TEST_SEED"), Some("567890123"));
        assert_eq!(get(&p, "ADAM_TEST_REQUIRE_TOXIPROXY"), None);
        assert_eq!(get(&p, "ADAM_TEST_REQUIRE_PG_STAT"), None);
        assert_eq!(arg_after(&p, "--profile"), "stronger");
        assert_eq!(
            p.cargo_args[..4],
            ["nextest", "run", "--profile", "stronger"]
        );
        assert_eq!(
            arg_after(&p, "--features"),
            "adam-store-testkit/stronger,adam-memory-testkit/stronger,adam-memory/stronger,adam-store-sqlite/stronger,adam-store-postgres/stronger,adam-store-mongodb/stronger,adam-memory-redis/stronger,adam-store-postgres/memory"
        );
        let packages: Vec<&str> = p
            .cargo_args
            .windows(2)
            .filter(|w| w[0] == "-p")
            .map(|w| w[1].as_str())
            .collect();
        assert_eq!(
            packages,
            [
                "adam-store-testkit",
                "adam-memory-testkit",
                "adam-memory",
                "adam-store-sqlite",
                "adam-store-postgres",
                "adam-store-mongodb",
                "adam-memory-redis"
            ]
        );
    }

    #[test]
    fn the_default_filter_runs_the_conformance_races_and_never_the_wire_or_the_pooler() {
        let p = plan(Mode::Quick, &[], &no_env, 0);
        assert_eq!(
            arg_after(&p, "-E"),
            format!(
                "((binary(~stronger_) | test(/{CONFORMANCE_RACES}/))) & !({WIRE}) & !binary_id(adam-store-postgres::pooler)"
            )
        );
    }

    #[test]
    fn the_modes_set_their_counts() {
        let full = plan(Mode::Full, &[], &no_env, 0);
        assert_eq!(get(&full, "ADAM_TEST_CASES"), Some("4096"));
        assert_eq!(get(&full, "ADAM_TEST_MAX_OPS"), Some("80"));
        assert_eq!(get(&full, "ADAM_TEST_RACE_ROUNDS"), Some("200"));
        assert_eq!(get(&full, "ADAM_TEST_BUDGETS"), Some("all"));
        assert_eq!(get(&full, "ADAM_TEST_FAULT_SCRIPTS"), None);
        assert_eq!(arg_after(&full, "--profile"), "stronger");

        let deep = plan(Mode::Deep, &[], &no_env, 0);
        assert_eq!(get(&deep, "ADAM_TEST_CASES"), Some("8192"));
        assert_eq!(get(&deep, "ADAM_TEST_MAX_OPS"), Some("120"));
        assert_eq!(get(&deep, "ADAM_TEST_RACE_ROUNDS"), Some("600"));
        assert_eq!(get(&deep, "ADAM_TEST_FAULT_SCRIPTS"), Some("32"));
        assert_eq!(get(&deep, "ADAM_TEST_FAULT_MAX_OPS"), Some("60"));
        assert_eq!(get(&deep, "ADAM_TEST_SKEW_CASES"), Some("2048"));
        assert_eq!(arg_after(&deep, "--profile"), "stronger-deep");
    }

    #[test]
    fn a_variable_overrides_its_mode_and_an_empty_one_does_not() {
        let env = |n: &str| match n {
            "ADAM_TEST_CASES" => Some("7".to_string()),
            "ADAM_TEST_MAX_OPS" => Some(String::new()),
            "ADAM_TEST_SEED" => Some("42".to_string()),
            "ADAM_TEST_FAULT_SCRIPTS" => Some("3".to_string()),
            _ => None,
        };
        let p = plan(Mode::Deep, &[], &env, 99);
        assert_eq!(get(&p, "ADAM_TEST_CASES"), Some("7"));
        assert_eq!(get(&p, "ADAM_TEST_MAX_OPS"), Some("120"));
        assert_eq!(get(&p, "ADAM_TEST_SEED"), Some("42"));
        assert_eq!(get(&p, "ADAM_TEST_FAULT_SCRIPTS"), Some("3"));
    }

    #[test]
    fn budgets_alone_is_the_performance_gate_and_must_find_its_module() {
        let p = plan(Mode::Full, &[Adapter::Budgets], &no_env, 0);
        assert_eq!(get(&p, "ADAM_TEST_REQUIRE_PG_STAT"), Some("1"));
        assert_eq!(
            arg_after(&p, "-E"),
            format!(
                "(binary(=stronger_budgets)) & !({WIRE}) & !binary_id(adam-store-postgres::pooler)"
            )
        );
        assert_eq!(
            arg_after(&p, "--features"),
            "adam-store-postgres/stronger,adam-store-postgres/memory"
        );
    }

    #[test]
    fn a_named_adapter_leaves_the_budgets_target_out() {
        let p = plan(Mode::Quick, &[Adapter::Postgres], &no_env, 0);
        assert_eq!(get(&p, "ADAM_TEST_REQUIRE_PG_STAT"), None);
        assert!(arg_after(&p, "-E").contains("& !binary(=stronger_budgets)"));
        assert_eq!(arg_after(&p, "--features"), "adam-store-postgres/stronger");
    }

    #[test]
    fn faults_alone_runs_the_wire_suites_and_requires_the_proxy() {
        let p = plan(Mode::Full, &[Adapter::Faults], &no_env, 0);
        assert_eq!(get(&p, "ADAM_TEST_REQUIRE_TOXIPROXY"), Some("1"));
        assert_eq!(
            arg_after(&p, "-E"),
            format!("{WIRE} & !binary_id(adam-store-postgres::pooler)")
        );
        assert_eq!(
            arg_after(&p, "--features"),
            "adam-store-postgres/stronger,adam-store-mongodb/stronger"
        );
    }

    #[test]
    fn faults_with_another_adapter_adds_the_wire_suites_to_its_filter() {
        let p = plan(Mode::Full, &[Adapter::Redis, Adapter::Faults], &no_env, 0);
        let e = arg_after(&p, "-E");
        assert!(e.starts_with("((binary(~stronger_) | test(/"), "{e}");
        assert!(
            e.contains(&format!(") & !binary(=stronger_budgets)) | ({WIRE})")),
            "{e}"
        );
        assert!(e.ends_with(" & !binary_id(adam-store-postgres::pooler)"));
    }

    #[test]
    fn a_crate_shared_by_two_adapters_is_named_once() {
        let p = plan(
            Mode::Quick,
            &[Adapter::Postgres, Adapter::Faults],
            &no_env,
            0,
        );
        let n = p
            .cargo_args
            .iter()
            .filter(|a| *a == "adam-store-postgres")
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn the_banner_and_the_replay_line_name_the_run() {
        let p = plan(Mode::Full, &[Adapter::Redis, Adapter::Memory], &no_env, 5);
        assert_eq!(
            p.banner,
            "stronger-tests: mode=full seed=5 cases=4096 max_ops=80 race_rounds=200 adapters=redis memory"
        );
        assert_eq!(
            p.replay,
            "stronger-tests: replay with ADAM_TEST_SEED=5 cargo xtask ci stronger --full --only redis --only memory"
        );
        let d = plan(Mode::Quick, &[], &no_env, 5);
        assert!(
            d.banner
                .ends_with("adapters=memory sqlite postgres mongodb redis budgets")
        );
        assert!(d.replay.ends_with("--quick --only memory --only sqlite --only postgres --only mongodb --only redis --only budgets"));
        assert_eq!(DEFAULT_ONLY.len(), 6);
    }

    #[test]
    fn the_last_mode_flag_wins() {
        use clap::Parser;
        #[derive(Parser)]
        struct P {
            #[command(flatten)]
            o: Opts,
        }
        assert_eq!(mode_of(&P::parse_from(["x"]).o), Mode::Quick);
        assert_eq!(mode_of(&P::parse_from(["x", "--full"]).o), Mode::Full);
        assert_eq!(
            mode_of(&P::parse_from(["x", "--full", "--deep"]).o),
            Mode::Deep
        );
        assert_eq!(
            mode_of(&P::parse_from(["x", "--deep", "--quick"]).o),
            Mode::Quick
        );
        let o = P::parse_from(["x", "--only", "redis", "--only", "faults"]).o;
        assert_eq!(o.only, [Adapter::Redis, Adapter::Faults]);
        assert!(P::try_parse_from(["x", "--only", "oracle"]).is_err());
        assert_eq!(Adapter::Mongodb.name(), "mongodb");
    }
}
