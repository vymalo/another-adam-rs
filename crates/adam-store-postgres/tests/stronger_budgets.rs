//! ADR 0095, T4 (the performance gate): every `Store` operation of the B1 workload stays inside `budgets.toml`.
//!
//! * **Statements are exact.** The server counts them (`pg_stat_statements`, reset before the counted call): a count
//!   that differs from the budget, above or below it, is red. A statement added to an operation fails here.
//! * **Latency is a ratio**, never an absolute: `min(operation) / min(load_run)` over `ADAM_B1_N` calls of one pass.
//!   The workload runs **twice**, each operation's better ratio counts, and it is red only when **both** passes exceed
//!   its `max_ratio`. The p99 is printed and written to `b1.json`, never gated.
//!
//! Needs a PostgreSQL started with `-c shared_preload_libraries=pg_stat_statements` (a CI service container cannot
//! pass it: `.github/workflows/stronger.yml` starts the server in a step). Without the module the test **skips** with a
//! message, and **fails** instead under `ADAM_TEST_REQUIRE_PG_STAT=1` (and a missing URL under
//! `ADAM_TEST_REQUIRE_DB=1`, as everywhere).
//!
//! * `ADAM_TEST_BUDGETS=statements` gates statements only (one pass, few calls: `tools/stronger-tests.sh --quick`);
//!   `all` (the default) gates both.
//! * `ADAM_B1_N` is the timed calls per operation: 500 (the ADR's count), 20 when only statements are gated.
//! * `ADAM_B1_JSON` is where `b1.json` goes (default: cargo's per-target temporary directory).
//!
//! A budget is changed only by a pull request that says why, and never rises to get a run through (ADR 0095 decision 4).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod b1;
mod support;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use b1::Report;
use serde::Deserialize;
use serde_json::json;

const BUDGETS: &str = include_str!("budgets.toml");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Budgets {
    /// The operation every ratio is taken against.
    reference: String,
    operations: BTreeMap<String, Budget>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    /// The statements the server runs for one call: exact.
    statements: i64,
    /// The ceiling of `min(operation) / min(reference)`. Absent for the reference itself only.
    max_ratio: Option<f64>,
    /// A cargo feature the operation's measurement needs (`memory`): without it the operation is not measured.
    requires: Option<String>,
}

impl Budgets {
    fn parse(text: &str) -> Result<Self, String> {
        let budgets: Self = toml::from_str(text).map_err(|e| format!("budgets.toml: {e}"))?;
        match budgets.operations.get(&budgets.reference) {
            Some(b) if b.max_ratio.is_none() => {}
            Some(_) => return Err("budgets.toml: the reference has no max_ratio".into()),
            None => return Err("budgets.toml: the reference has no entry".into()),
        }
        for (name, b) in &budgets.operations {
            if *name != budgets.reference && b.max_ratio.is_none() {
                return Err(format!("budgets.toml: {name} has no max_ratio"));
            }
            if b.requires.as_deref().is_some_and(|f| f != "memory") {
                return Err(format!("budgets.toml: {name} requires an unknown feature"));
            }
        }
        Ok(budgets)
    }
}

fn feature_on(feature: &str) -> bool {
    feature == "memory" && cfg!(feature = "memory")
}

fn min_us(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1e6
}

/// Every way `passes` leaves the budgets. `latency` is whether the ratios are gated.
fn violations(budgets: &Budgets, passes: &[Report], latency: bool) -> Vec<String> {
    let mut red = Vec::new();
    for (k, pass) in passes.iter().enumerate() {
        for row in &pass.rows {
            let Some(budget) = budgets.operations.get(&row.name) else {
                red.push(format!(
                    "{}: measured but has no entry in budgets.toml (pass {})",
                    row.name,
                    k + 1
                ));
                continue;
            };
            if row.statements != Some(budget.statements) {
                red.push(format!(
                    "{}: statements {:?}, budget {} (exact; pass {})",
                    row.name,
                    row.statements,
                    budget.statements,
                    k + 1
                ));
            }
        }
        for (name, budget) in &budgets.operations {
            let measured = pass.rows.iter().any(|r| r.name == *name);
            let expected = budget.requires.as_deref().is_none_or(feature_on);
            if expected && !measured {
                red.push(format!(
                    "{name}: in budgets.toml but not measured (pass {})",
                    k + 1
                ));
            }
        }
    }
    if !latency {
        return red;
    }
    for (name, budget) in &budgets.operations {
        let Some(max) = budget.max_ratio else {
            continue;
        };
        let ratios: Vec<f64> = passes
            .iter()
            .filter_map(|p| ratio(p, name, &budgets.reference))
            .collect();
        if ratios.len() == passes.len() && ratios.iter().all(|r| *r > max) {
            let best = ratios.iter().copied().fold(f64::INFINITY, f64::min);
            red.push(format!(
                "{name}: ratio to {} {best:.2} in the better of {} passes ({}), budget {max:.2}",
                budgets.reference,
                passes.len(),
                ratios
                    .iter()
                    .map(|r| format!("{r:.2}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    red
}

/// `min(name) / min(reference)` of one pass.
fn ratio(pass: &Report, name: &str, reference: &str) -> Option<f64> {
    let op = pass.rows.iter().find(|r| r.name == name)?;
    let reference = pass.rows.iter().find(|r| r.name == reference)?;
    Some(min_us(op.min) / min_us(reference.min))
}

fn truthy(var: &str) -> bool {
    matches!(std::env::var(var).as_deref(), Ok("1") | Ok("true"))
}

fn json_path() -> PathBuf {
    std::env::var_os("ADAM_B1_JSON").map_or_else(
        || PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("b1.json"),
        PathBuf::from,
    )
}

/// The table printed (and put on the job's summary) and the `b1.json` written, for the passes and the verdict.
fn report(budgets: &Budgets, passes: &[Report], latency: bool) {
    let mut table = String::new();
    let _ = writeln!(
        table,
        "\n| operation | statements | budget | min (µs) | ratio | best ratio | max ratio | p50 (µs) | p99 (µs) |"
    );
    let _ = writeln!(table, "|---|---:|---:|---:|---:|---:|---:|---:|---:|");
    let mut ops = Vec::new();
    for row in &passes[0].rows {
        let budget = budgets.operations.get(&row.name);
        let ratios: Vec<f64> = passes
            .iter()
            .filter_map(|p| ratio(p, &row.name, &budgets.reference))
            .collect();
        let best = ratios.iter().copied().fold(f64::INFINITY, f64::min);
        let _ = writeln!(
            table,
            "| {} | {} | {} | {:.0} | {} | {best:.2} | {} | {:.0} | {:.0} |",
            row.name,
            row.statements.map_or("n/a".to_owned(), |n| n.to_string()),
            budget.map_or("-".to_owned(), |b| b.statements.to_string()),
            min_us(row.min),
            ratios
                .iter()
                .map(|r| format!("{r:.2}"))
                .collect::<Vec<_>>()
                .join(" / "),
            budget
                .and_then(|b| b.max_ratio)
                .map_or("-".to_owned(), |m| format!("{m:.2}")),
            min_us(row.p50),
            min_us(row.p99),
        );
        ops.push(json!({
            "operation": row.name,
            "statements": row.statements,
            "budget_statements": budget.map(|b| b.statements),
            "min_us": min_us(row.min),
            "p50_us": min_us(row.p50),
            "p99_us": min_us(row.p99),
            "ratios": ratios,
            "best_ratio": best,
            "max_ratio": budget.and_then(|b| b.max_ratio),
        }));
    }
    println!(
        "server {}; {} timed calls per operation, {} pass(es), latency {}; p99 is reported, not gated{table}",
        passes[0].version,
        passes[0].n,
        passes.len(),
        if latency { "gated" } else { "not gated" },
    );
    let path = json_path();
    let doc = json!({ "server": passes[0].version, "n": passes[0].n, "passes": passes.len(), "operations": ops });
    match std::fs::write(&path, serde_json::to_vec_pretty(&doc).unwrap()) {
        Ok(()) => println!("b1.json: {}", path.display()),
        Err(e) => eprintln!("b1.json not written to {}: {e}", path.display()),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_operation_stays_inside_its_budget() {
    let budgets = Budgets::parse(BUDGETS).unwrap();
    let Some(url) = support::test_url() else {
        return;
    };
    let admin = support::pool(&url, 1);
    if !b1::counting_available(&admin).await {
        let why = "pg_stat_statements is not loaded: start PostgreSQL with `-c shared_preload_libraries=pg_stat_statements` \
                   (docs/how-to/testing.md, \"The performance budgets\")";
        assert!(
            !truthy("ADAM_TEST_REQUIRE_PG_STAT"),
            "the budgets cannot be gated ({why}) and ADAM_TEST_REQUIRE_PG_STAT=1 forbids skipping"
        );
        eprintln!("skipped: {why}");
        return;
    }
    let latency = match std::env::var("ADAM_TEST_BUDGETS").as_deref() {
        Ok("statements") => false,
        Ok("all") | Err(_) => true,
        Ok(other) => panic!("ADAM_TEST_BUDGETS is `statements` or `all`, not `{other}`"),
    };
    let n: usize = std::env::var("ADAM_B1_N")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(if latency { 500 } else { 20 });
    let mut passes = vec![b1::run(&url, n).await];
    if latency {
        passes.push(b1::run(&url, n).await);
    }
    report(&budgets, &passes, latency);
    let red = violations(&budgets, &passes, latency);
    assert!(
        red.is_empty(),
        "the performance budgets (crates/adam-store-postgres/tests/budgets.toml) are exceeded:\n  {}",
        red.join("\n  ")
    );
}

// The checker itself: no database, so these run wherever the target is built.
#[cfg(test)]
mod checker {
    use super::*;
    use b1::Row;
    use std::time::Duration;

    fn row(name: &str, statements: i64, min_us: u64) -> Row {
        Row {
            name: name.to_owned(),
            statements: Some(statements),
            p50: Duration::from_micros(min_us),
            p99: Duration::from_micros(min_us * 3),
            min: Duration::from_micros(min_us),
        }
    }

    fn pass(rows: Vec<Row>) -> Report {
        Report {
            version: "test".into(),
            n: 1,
            counting: true,
            rows,
        }
    }

    fn budgets() -> Budgets {
        Budgets::parse(
            r#"
reference = "ref"
[operations.ref]
statements = 1
[operations.op]
statements = 1
max_ratio = 3.0
[operations.mem]
statements = 1
max_ratio = 3.0
requires = "memory"
"#,
        )
        .unwrap()
    }

    fn rows(op_statements: i64, op_us: u64) -> Vec<Row> {
        let mut rows = vec![row("ref", 1, 100), row("op", op_statements, op_us)];
        if cfg!(feature = "memory") {
            rows.push(row("mem", 1, 100));
        }
        rows
    }

    #[test]
    fn the_shipped_budgets_parse() {
        Budgets::parse(BUDGETS).unwrap();
    }

    #[test]
    fn an_added_statement_is_red_and_so_is_a_removed_one() {
        let b = budgets();
        assert!(violations(&b, &[pass(rows(1, 100))], true).is_empty());
        let red = violations(&b, &[pass(rows(2, 100))], true);
        assert_eq!(red.len(), 1, "{red:?}");
        assert!(red[0].starts_with("op: statements Some(2), budget 1"));
        assert_eq!(violations(&b, &[pass(rows(0, 100))], false).len(), 1);
    }

    #[test]
    fn latency_is_red_only_when_both_passes_exceed() {
        let b = budgets();
        // ratio 4.0 (over 3.0) then 2.0: the better one counts.
        let mixed = [pass(rows(1, 400)), pass(rows(1, 200))];
        assert!(violations(&b, &mixed, true).is_empty());
        let both = [pass(rows(1, 400)), pass(rows(1, 350))];
        let red = violations(&b, &both, true);
        assert_eq!(red.len(), 1, "{red:?}");
        assert!(red[0].contains("3.50"), "{red:?}");
        // Statements-only mode does not look at time.
        assert!(violations(&b, &both, false).is_empty());
    }

    #[test]
    fn an_operation_without_a_budget_or_a_budget_without_an_operation_is_red() {
        let b = budgets();
        let mut extra = rows(1, 100);
        extra.push(row("new_op", 1, 100));
        assert_eq!(violations(&b, &[pass(extra)], false).len(), 1);
        let mut missing = rows(1, 100);
        missing.retain(|r| r.name != "op");
        assert_eq!(violations(&b, &[pass(missing)], false).len(), 1);
    }

    #[test]
    fn a_malformed_budget_file_is_refused() {
        assert!(Budgets::parse("reference = \"ref\"\n[operations.ref]\nstatements = 1\n[operations.x]\nstatements = 1\n").is_err());
        assert!(
            Budgets::parse(
                "reference = \"ref\"\n[operations.x]\nstatements = 1\nmax_ratio = 2.0\n"
            )
            .is_err()
        );
    }
}
