//! Compares each catalog fixture of `adam-ui` with the published file at the commit that
//! `crates/adam-ui/tests/fixtures/UPSTREAM` names, the conformance blocks of `choices-v7-vectors.json`
//! and `choices-v8-vectors.json` with the ones on the contract page at their commit, and the A2UI v1.0
//! schemas of `crates/adam-ui/tests/a2ui-v1_0/` with the upstream files at the commit its `UPSTREAM`
//! names. A catalog line with a fourth field (the path of a page) is the body of the page's
//! `json catalog-<n>` block at that commit, not a file. Needs `curl` and the network (CI, job `docs`).
//! `UI_CATALOG_CONTRACT=<file>` reads the contract page from a file instead of fetching it;
//! `UI_CATALOG_CONTRACT_V2=<file>` does the same for the `ui-catalog-v2` page that the catalogs from
//! version 9 are read from.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use regex::Regex;

use crate::util::{TempDir, curl_to, root, sha256_hex};

const BASE: &str = "https://raw.githubusercontent.com/vymalo/another-agentic-system";
const CATALOG_PATH: &str = "web/src/features/chat/lib/a2ui/catalog/catalog.json";

/// The body of the page's `json catalog-<n>` block.
pub fn catalog_block(page: &str, n: &str) -> Option<String> {
    let re = Regex::new(&format!(
        r"(?ms)^```json catalog-{}\n(.*?)^```$",
        regex::escape(n)
    ))
    .expect("an escaped number");
    re.captures(page).map(|c| c[1].to_string())
}

/// The vector blocks of a choices file: the key of each in the vendored file for the page's tag.
pub fn blocks_of(file: &str) -> Option<BTreeMap<&'static str, &'static str>> {
    let pairs: &[(&str, &str)] = match file {
        "choices-v7-vectors.json" => &[
            ("vectors", "vectors"),
            ("whole-answers", "wholeAnswers"),
            ("invalid-questions", "invalidQuestions"),
            ("surfaces", "surfaces"),
            ("questions", "questions"),
            ("answers", "answers"),
        ],
        "choices-v8-vectors.json" => &[("v8-surfaces", "v8Surfaces")],
        _ => return None,
    };
    Some(pairs.iter().copied().collect())
}

/// The problems of a vendored file against the page's blocks: missing, different, extra.
pub fn compare_blocks(
    page: &str,
    vendored: &serde_json::Value,
    wanted: &BTreeMap<&str, &str>,
) -> Result<Vec<String>> {
    let re = Regex::new(r"(?ms)^```json (\S+)\n(.*?)^```$").expect("fixed");
    let mut found: BTreeMap<&str, serde_json::Value> = BTreeMap::new();
    for c in re.captures_iter(page) {
        if let Some(key) = wanted.get(&c[1]) {
            let v = serde_json::from_str(&c[2])
                .with_context(|| format!("parse the `json {}` block of the page", &c[1]))?;
            found.insert(key, v);
        }
    }
    let mut bad = Vec::new();
    for key in wanted.values() {
        match found.get(key) {
            None => bad.push(format!("MISSING  the page has no `json` block for {key}")),
            Some(v) if Some(v) != vendored.get(key) => {
                bad.push(format!(
                    "DIFFERS  {key} of the vendored file is not the page's block"
                ));
            }
            Some(_) => {}
        }
    }
    let extra: Vec<&str> = vendored
        .as_object()
        .map(|o| {
            o.keys()
                .map(String::as_str)
                .filter(|k| !wanted.values().any(|w| w == k))
                .collect()
        })
        .unwrap_or_default();
    if !extra.is_empty() {
        bad.push(format!(
            "EXTRA    the vendored file has {}, which the page does not have",
            extra.join(", ")
        ));
    }
    Ok(bad)
}

fn fetch_text(url: &str, tmp: &Path) -> Result<String> {
    let out = tmp.join("fetched");
    curl_to(url, &out)?;
    std::fs::read_to_string(&out).with_context(|| format!("read {}", out.display()))
}

fn page_text(env: &str, url: &str, tmp: &Path) -> Result<String> {
    match std::env::var(env).ok().filter(|v| !v.is_empty()) {
        Some(file) => std::fs::read_to_string(&file).with_context(|| format!("read {file}")),
        None => fetch_text(url, tmp),
    }
}

pub fn run() -> Result<()> {
    let tmp = TempDir::new("vendored-catalogs")?;
    let fixtures = root().join("crates/adam-ui/tests/fixtures");
    let upstream = std::fs::read_to_string(fixtures.join("UPSTREAM"))
        .context("read the fixtures' UPSTREAM")?;
    let mut failed = false;
    for line in upstream.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let Some(&file) = f.first() else { continue };
        let commit = f.get(1).copied().unwrap_or("");
        let digest = f.get(2).copied().unwrap_or("");
        let page = f.get(3).copied().unwrap_or("");
        let vendored_path = fixtures.join(file);
        if file.starts_with("catalog-v") && file.ends_with(".json") {
            let (body, src) = if page.is_empty() {
                let url = format!("{BASE}/{commit}/{CATALOG_PATH}");
                (fetch_text(&url, tmp.path())?, url)
            } else {
                let n = file
                    .trim_start_matches("catalog-v")
                    .trim_end_matches(".json");
                let text = page_text(
                    "UI_CATALOG_CONTRACT_V2",
                    &format!("{BASE}/{commit}/{page}"),
                    tmp.path(),
                )?;
                let Some(block) = catalog_block(&text, n) else {
                    eprintln!("MISSING  the page has no `json catalog-{n}` block");
                    failed = true;
                    continue;
                };
                (block, format!("the `json catalog-{n}` block of {page}"))
            };
            if std::fs::read(&vendored_path).ok().as_deref() == Some(body.as_bytes()) {
                println!("ok       {file} at {commit} ({digest})");
            } else {
                eprintln!("DIFFERS  {file} from {src}");
                failed = true;
            }
        } else if file.starts_with("choices-v") && file.ends_with("-vectors.json") {
            // `digest` is the path of the page here.
            let Some(wanted) = blocks_of(file) else {
                eprintln!("UNKNOWN  {file} has no list of blocks in the vendored-catalogs check");
                failed = true;
                continue;
            };
            let text = page_text(
                "UI_CATALOG_CONTRACT",
                &format!("{BASE}/{commit}/{digest}"),
                tmp.path(),
            )?;
            let vendored: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(&vendored_path).with_context(|| format!("read {file}"))?,
            )
            .with_context(|| format!("parse {file}"))?;
            let bad = compare_blocks(&text, &vendored, &wanted)?;
            if bad.is_empty() {
                println!("ok       {file} at {commit} (the blocks of {digest})");
            } else {
                for b in &bad {
                    eprintln!("{b}");
                }
                eprintln!("DIFFERS  {file} from the blocks of {digest} at {commit}");
                failed = true;
            }
        }
    }

    // The A2UI v1.0 schemas: each file is the upstream file at the commit, and has the SHA-256 the record gives.
    let schemas = root().join("crates/adam-ui/tests/a2ui-v1_0");
    let record =
        std::fs::read_to_string(schemas.join("UPSTREAM")).context("read the schemas' UPSTREAM")?;
    let value_of = |key: &str| {
        record
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{key}=")))
            .unwrap_or("")
            .to_string()
    };
    let (repo, commit) = (value_of("repo"), value_of("commit"));
    for line in record.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(&file), Some(&sha), Some(&upath)) = (f.first(), f.get(1), f.get(2)) else {
            continue;
        };
        if file.starts_with('#') || file.starts_with("repo=") || file.starts_with("commit=") {
            continue;
        }
        let url = format!("https://raw.githubusercontent.com/{repo}/{commit}/{upath}");
        let out = tmp.path().join("schema");
        curl_to(&url, &out)?;
        let upstream_bytes = std::fs::read(&out)?;
        let vendored = std::fs::read(schemas.join(file)).unwrap_or_default();
        if upstream_bytes != vendored {
            eprintln!("DIFFERS  {file} from {repo} at {commit} ({upath})");
            failed = true;
        } else if sha256_hex(&vendored) != sha {
            eprintln!("SHA      {file} is the upstream file but UPSTREAM records another SHA-256");
            failed = true;
        } else {
            println!("ok       {file} at {repo} {commit} ({sha})");
        }
    }
    if failed {
        bail!("vendored-catalogs: a vendored file differs from upstream");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "# Page\n```json catalog-9\n{\"a\": 1}\n```\ntext\n```json surfaces\n[1,2]\n```\n```json other\n{}\n```\n";

    #[test]
    fn a_catalog_block_is_the_body_between_the_fences() {
        assert_eq!(catalog_block(PAGE, "9").as_deref(), Some("{\"a\": 1}\n"));
        assert_eq!(catalog_block(PAGE, "8"), None);
    }

    #[test]
    fn the_blocks_of_a_choices_file_are_listed() {
        assert_eq!(blocks_of("choices-v8-vectors.json").unwrap().len(), 1);
        assert_eq!(blocks_of("choices-v7-vectors.json").unwrap().len(), 6);
        assert!(blocks_of("choices-v9-vectors.json").is_none());
    }

    #[test]
    fn equal_blocks_pass_and_a_missing_different_and_extra_one_fail() {
        let wanted: BTreeMap<&str, &str> = [("surfaces", "surfaces")].into_iter().collect();
        let same = serde_json::json!({"surfaces": [1, 2]});
        assert!(compare_blocks(PAGE, &same, &wanted).unwrap().is_empty());
        let differs = serde_json::json!({"surfaces": [1]});
        assert_eq!(
            compare_blocks(PAGE, &differs, &wanted).unwrap(),
            vec!["DIFFERS  surfaces of the vendored file is not the page's block"]
        );
        let extra = serde_json::json!({"surfaces": [1, 2], "more": 1});
        assert_eq!(
            compare_blocks(PAGE, &extra, &wanted).unwrap(),
            vec!["EXTRA    the vendored file has more, which the page does not have"]
        );
        let gone: BTreeMap<&str, &str> = [("nothing", "nothing")].into_iter().collect();
        assert_eq!(
            compare_blocks(PAGE, &same, &gone).unwrap()[0],
            "MISSING  the page has no `json` block for nothing"
        );
    }
}
