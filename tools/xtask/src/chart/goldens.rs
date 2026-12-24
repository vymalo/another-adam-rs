//! Writes the five goldens of `deploy/coder/tests/golden` from the chart, with the values `render-check` compares each
//! against. A release moves the chart's version and appVersion, which are in two labels of every object and, through
//! them, in the checksums of the ConfigMaps a pod reads, so release-please.yml runs this on the release branch
//! (`cargo xtask release sync`, ADR 0084). Run it by hand only for a deliberate change to a render, and read the diff:
//! `render-check` is what says the goldens are right.

use anyhow::{Context, Result, bail};

use super::values::{CHART, Values, run_pods, tagged};
use crate::util::root;

/// Every setting of the database's pool. `0` is a value.
pub const DATABASE_POOL: [&str; 7] = [
    "database.pool.maxConnections=40",
    "database.pool.minConnections=0",
    "database.pool.acquireTimeoutMs=5000",
    "database.pool.idleTimeoutMs=60000",
    "database.pool.maxLifetimeMs=1800000",
    "database.statementTimeoutMs=0",
    "database.directUrlSecret.name=coder-db-direct",
];

/// The name and the values of each golden.
fn goldens() -> [(&'static str, Values); 5] {
    [
        ("combined", tagged()),
        ("run-pods", run_pods()),
        (
            "a2a-split",
            tagged()
                .set("topology=split")
                .set("a2a.push.allowedUrls={hooks.example.com}")
                .set("a2a.cardSigning.secretName=coder-card-key"),
        ),
        (
            "cache",
            run_pods().set("cache.allowedClaims={shared-cache}"),
        ),
        ("database-pool", tagged().sets(&DATABASE_POOL)),
    ]
}

pub fn run() -> Result<()> {
    // Every render first: a chart that fails half way must not leave some of the goldens rewritten.
    let mut files = Vec::new();
    for (name, values) in goldens() {
        let out = values.template().context("run helm")?;
        if !out.success() {
            bail!("render-goldens: {name}: {}", out.stderr.trim());
        }
        files.push((name, out.stdout));
    }
    for (name, text) in files {
        let path = root().join(format!("{CHART}/tests/golden/{name}.yaml"));
        std::fs::write(&path, text).with_context(|| format!("write {}", path.display()))?;
    }
    println!("render-goldens: wrote combined, run-pods, a2a-split, cache and database-pool");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_golden_of_the_folder_is_written() {
        let mut names: Vec<String> = std::fs::read_dir(root().join(CHART).join("tests/golden"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let mut want: Vec<String> = goldens().iter().map(|(n, _)| format!("{n}.yaml")).collect();
        want.sort();
        assert_eq!(names, want);
    }
}
