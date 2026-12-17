//! Every action a workflow uses stays at or above the major recorded in `tools/workflow-pins.txt`,
//! so a pin cannot slip back to a major the repository has already left. A copied workflow is the
//! usual way it happens, so this is a scan. It also checks `mise.toml`, the local toolchain: each
//! pin there equals the version the workflows use.
//!
//! **What a floor is.** Each line of the table is the major this repository's workflows use today,
//! which makes it an anti-regression floor and nothing more: it is not a claim that the action runs
//! on node24 at that major, and a minor version is never checked.
//!
//! A pin is read as `owner/repo@<ref>`: the whole string before the last `@` is the table key, so a
//! reusable workflow or a `docker://` image needs a row of its own. A tag (`v7`, `v7.0.1`) gives its
//! major directly; a 40-character SHA must name it in the `# vX.Y.Z` comment that follows it (only as
//! good as its author); a branch ref (`stable`, `master`, `1.98`) is allowed only where the table
//! says `-`. A `uses:` of a local action (`./...`) is not a pin.
//!
//! Known limits, stated rather than hidden: a `uses:` inside a `run:` block is read as a pin; a
//! `uses:` written in flow style, with a quoted key, with a space before the colon, or with its value
//! on the next line is refused instead of passed (the message says which); and the major of a SHA pin
//! is whatever its comment claims.

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{files_with_ext, read};

const TABLE: &str = "tools/workflow-pins.txt";

/// The compiled patterns, built once per run.
struct Rx {
    flow: Regex,
    unreadable: Regex,
    uses: Regex,
    sha_comment: Regex,
}

impl Rx {
    fn new() -> Self {
        let r = |p: &str| Regex::new(p).expect("a fixed pattern");
        Self {
            // Flow style is matched anywhere a mapping key can start (`{uses:`, `[{uses:`, `,uses:`).
            flow: r(r#"[\]\[{,]\s*["']?uses["']?\s*:"#),
            unreadable: r(r#"^["']uses["']\s*:|^uses\s+:|^uses:\s*$"#),
            uses: r(r"^\s*(-\s+)?uses:\s+(\S+)"),
            sha_comment: r(r"^\s*# *v([0-9]+)\."),
        }
    }
}

/// The table: `(action, floor)` rows in file order. A floor is `-` or a number.
type Rows = Vec<(String, String)>;

/// The rows of a table, or the problems with it: a row is `action major`, the major is a number or
/// `-`, short enough to compare, and an action appears once (a second line is ignored by the lookup,
/// so a lower floor above the real one would silently lower it).
fn validate_table(file: &str, text: &str) -> Result<Rows, Vec<String>> {
    let mut rows = Rows::new();
    let mut bad = Vec::new();
    for (i, row) in text.lines().enumerate() {
        let n = i + 1;
        if row.is_empty() || row.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = row.split_whitespace().collect();
        if fields.len() != 2 {
            bad.push(format!("{file}:{n}: expected 'action major', read '{row}'"));
            continue;
        }
        let (action, floor) = (fields[0], fields[1]);
        if floor != "-" {
            if !floor.chars().all(|c| c.is_ascii_digit()) {
                bad.push(format!(
                    "{file}:{n}: the floor '{floor}' is neither a number nor -"
                ));
                continue;
            }
            if floor.len() > 4 {
                bad.push(format!(
                    "{file}:{n}: the floor '{floor}' is longer than any action major"
                ));
                continue;
            }
        }
        if rows.iter().any(|(a, _)| a == action) {
            bad.push(format!(
                "{file}:{n}: {action} is recorded twice; the first line wins, so the second is ignored"
            ));
            continue;
        }
        rows.push((action.to_string(), floor.to_string()));
    }
    if bad.is_empty() { Ok(rows) } else { Err(bad) }
}

/// Reads one line. `Ok(true)` when it holds a pin that was checked, `Ok(false)` when it holds none,
/// and `Err` with why when the pin is refused: below its floor, no major named on an action that has
/// one, written in a shape this line scan cannot read, or an action the table does not record.
fn check_ref(rx: &Rx, rows: &Rows, at: &str, line: &str) -> Result<bool, String> {
    let stripped = line.trim_start_matches(' ');
    // The same line with a list-item dash removed, so `- uses : x` is seen too.
    let key = match stripped.strip_prefix('-') {
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => stripped,
    };
    // Shapes a line scan cannot read are refused, never passed.
    if rx.flow.is_match(key) {
        return Err(format!(
            "{at}: flow-style uses: cannot be read; write it as a list item"
        ));
    }
    if rx.unreadable.is_match(key) {
        return Err(format!(
            "{at}: this uses: cannot be read (quoted key, space before the colon, or the value on the next line); write 'uses: <ref>' on one line"
        ));
    }
    let Some(caps) = rx.uses.captures(line) else {
        return Ok(false);
    };
    let raw_ref = &caps[2];
    let mut pin_ref = raw_ref;
    for q in ['"', '\''] {
        if let Some(inner) = pin_ref.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            pin_ref = inner;
            break;
        }
    }
    if pin_ref.starts_with("./") {
        return Ok(true);
    }
    let action = pin_ref.rfind('@').map_or(pin_ref, |i| &pin_ref[..i]);
    let pin = pin_ref.find('@').map_or(pin_ref, |i| &pin_ref[i + 1..]);
    // The floor first: an action the table records as `-` is branch-pinned, so a SHA of it is a
    // hardening edit with no version to write.
    let Some((_, floor)) = rows.iter().find(|(a, _)| a == action) else {
        return Err(format!(
            "{at}: {action} is not in {TABLE}: record it, so a fallback cannot pass"
        ));
    };
    if floor == "-" {
        return Ok(true);
    }
    let mut major = String::new();
    let mut is_sha = false;
    if let Some(v) = pin
        .strip_prefix('v')
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
    {
        let m = v.split('.').next().unwrap_or("");
        if m.chars().all(|c| c.is_ascii_digit()) {
            major = m.to_string();
        }
    } else if pin.starts_with(|c: char| c.is_ascii_digit() || ('a'..='f').contains(&c))
        && pin.len() == 40
        && pin
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    {
        is_sha = true;
    }
    if is_sha {
        // Only the comment that follows this very ref: a later `# vX.` on the same line must not
        // answer for it. `raw_ref` keeps the quotes, so a quoted SHA still finds its own comment.
        let rest = line.split_once(raw_ref).map_or("", |(_, r)| r);
        match rx.sha_comment.captures(rest) {
            Some(c) => major = c[1].to_string(),
            None => {
                return Err(format!(
                    "{at}: {pin_ref} is pinned by SHA with no '# vX.Y.Z' comment right after it"
                ));
            }
        }
    }
    if major.is_empty() {
        return Err(format!(
            "{at}: {pin_ref} is pinned by '{pin}', which names no major, but {TABLE} records {floor}"
        ));
    }
    // A comparison that errors (a number too large) must refuse, not allow.
    let ok = matches!((major.parse::<i64>(), floor.parse::<i64>()), (Ok(m), Ok(f)) if m >= f);
    if !ok {
        return Err(format!(
            "{at}: {pin_ref} is major {major}, below the {floor} recorded in {TABLE}"
        ));
    }
    Ok(true)
}

/// Every line of a workflow or composite action: the number of pins read, and the refusals.
fn scan_text(rx: &Rx, rows: &Rows, name: &str, text: &str) -> (usize, Vec<String>) {
    let mut seen = 0;
    let mut refused = Vec::new();
    for (i, line) in text.lines().enumerate() {
        match check_ref(rx, rows, &format!("{name}:{}", i + 1), line) {
            Ok(true) => seen += 1,
            Ok(false) => {}
            // A refused pin was still a pin that was read.
            Err(m) => {
                if rx.uses.is_match(line) {
                    seen += 1;
                }
                refused.push(m);
            }
        }
    }
    (seen, refused)
}

/// A guard that has been narrowed (a lost comparison, a table lookup that always succeeds, a pattern
/// that no longer matches, a scan that reads nothing) passes everything and says nothing, so every
/// form is proven before the tree is read: the refusals are what the check exists for, the
/// allowances are what keeps it from being "fixed" by refusing the whole file.
const SHA: &str = "3d3c42e5aac5ba805825da76410c181273ba90b1";

fn refused_probes() -> Vec<(&'static str, String)> {
    let s = |x: &str| x.to_string();
    vec![
        (
            "a tag below the floor",
            s("      - uses: actions/checkout@v4"),
        ),
        (
            "a dotted tag below the floor",
            s("      - uses: actions/checkout@v4.2.2"),
        ),
        (
            "a suffixed tag below the floor",
            s("      - uses: actions/checkout@v4-rc"),
        ),
        (
            "one major below the floor",
            s("      - uses: actions/checkout@v6"),
        ),
        (
            "a major too large to compare",
            s("      - uses: actions/checkout@v99999999999999999999"),
        ),
        (
            "a uses: under a named step, with no dash",
            s("        uses: actions/checkout@v4"),
        ),
        (
            "a quoted tag below the floor",
            s("      - uses: \"actions/checkout@v4\""),
        ),
        (
            "a SHA whose comment is below the floor",
            format!("      - uses: actions/checkout@{SHA} # v4.2.2"),
        ),
        (
            "a SHA whose first comment is below the floor and a later one above",
            format!("      - uses: actions/checkout@{SHA} # v4.2.2, was # v7.0.0"),
        ),
        (
            "a SHA pin with no version comment",
            format!("      - uses: actions/checkout@{SHA}"),
        ),
        (
            "a short hex ref read as a branch",
            s("      - uses: actions/checkout@cafe # v7.0.0"),
        ),
        (
            "a branch ref on an action that has a major",
            s("      - uses: actions/checkout@main"),
        ),
        (
            "an action the table does not record",
            s("      - uses: some/unknown-action@v1"),
        ),
        (
            "an unrecorded action at a high major",
            s("      - uses: some/unknown-action@v999"),
        ),
        ("flow-style uses:", s("      - {uses: actions/checkout@v4}")),
        (
            "flow-style uses: in a flow sequence",
            s("    steps: [{uses: actions/checkout@v4}]"),
        ),
        (
            "a quoted uses: key",
            s("      \"uses\": actions/checkout@v4"),
        ),
        (
            "a space before the colon",
            s("      uses : actions/checkout@v4"),
        ),
        ("a value on the next line", s("      uses:")),
        (
            "a dashed space before the colon",
            s("      - uses : actions/checkout@v4"),
        ),
        (
            "a dashed quoted key",
            s("      - \"uses\": actions/checkout@v4"),
        ),
        (
            "a dashed single-quoted key",
            s("      - 'uses': actions/checkout@v4"),
        ),
        ("a dashed value on the next line", s("      - uses:")),
    ]
}

fn allowed_probes() -> Vec<(&'static str, String)> {
    let s = |x: &str| x.to_string();
    vec![
        ("a tag at the floor", s("      - uses: actions/checkout@v7")),
        (
            "a tag above the floor",
            s("      - uses: actions/checkout@v9.1.2"),
        ),
        (
            "a quoted tag at the floor",
            s("      - uses: \"actions/checkout@v7\""),
        ),
        (
            "a SHA whose comment is at the floor",
            format!("      - uses: actions/checkout@{SHA} # v7.0.1"),
        ),
        (
            "a quoted SHA at the floor",
            format!("      - uses: \"actions/checkout@{SHA}\" # v7.0.1"),
        ),
        (
            "a SHA of a branch-pinned action",
            s("      - uses: dtolnay/rust-toolchain@d1f0d4a9a0c4e3a0b9f2e3b1a5c6d7e8f9012345"),
        ),
        (
            "a branch ref the table records as -",
            s("      - uses: dtolnay/rust-toolchain@stable"),
        ),
        ("a local action", s("      - uses: ./.github/actions/thing")),
        (
            "a local action, quoted",
            s("      - uses: \"./.github/actions/thing\""),
        ),
    ]
}

fn probe_failures(rx: &Rx, rows: &Rows) -> Vec<String> {
    let mut failed = Vec::new();
    for (what, line) in refused_probes() {
        if check_ref(rx, rows, "probe", &line).is_ok() {
            failed.push(format!(
                "the pin check no longer refuses {what}: it was narrowed"
            ));
        }
    }
    for (what, line) in allowed_probes() {
        if check_ref(rx, rows, "probe", &line).is_err() {
            failed.push(format!(
                "the pin check now refuses {what}, which it must allow: it was narrowed"
            ));
        }
    }
    let wf = |pin: &str| format!("jobs:\n  x:\n    steps:\n      - uses: {pin}");
    if scan_text(rx, rows, "probe", &wf("actions/checkout@v4"))
        .1
        .is_empty()
    {
        failed.push(
            "the scan no longer refuses a workflow with a pin below the floor: it was narrowed"
                .into(),
        );
    }
    if !scan_text(rx, rows, "probe", &wf("actions/checkout@v7"))
        .1
        .is_empty()
    {
        failed.push("the scan now refuses a workflow whose pins are at the floor, which it must allow: it was narrowed".into());
    }
    for (what, text) in [
        ("a row with one field", "actions/checkout"),
        ("a row with three fields", "actions/checkout 7 extra"),
        ("a floor that is not a number", "actions/checkout v7"),
        ("an oversized floor", "actions/checkout 99999999999"),
        (
            "a duplicate action",
            "actions/checkout 7\nactions/checkout 4",
        ),
    ] {
        if validate_table("probe", text).is_ok() {
            failed.push(format!(
                "the table check no longer refuses {what}: it was narrowed"
            ));
        }
    }
    failed
}

/// The value of `key = "x"` or `key = { version = "x", ... }` in mise.toml, or "".
fn mise_pin(mise: &str, key: &str) -> String {
    let re = Regex::new(&format!(
        r#"^"?{}"? = ("([^"]*)"|\{{ version = "([^"]*)".*)$"#,
        regex::escape(key)
    ))
    .expect("an escaped key");
    mise.lines()
        .find_map(|l| re.captures(l))
        .map(|c| {
            c.get(2)
                .or(c.get(3))
                .map_or(String::new(), |m| m.as_str().to_string())
        })
        .unwrap_or_default()
}

fn first_capture(text: &str, pattern: &str) -> String {
    let re = Regex::new(pattern).expect("a fixed pattern");
    text.lines()
        .find_map(|l| re.captures(l))
        .map(|c| c[1].to_string())
        .unwrap_or_default()
}

fn is_exact(v: &str) -> bool {
    Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$")
        .expect("fixed")
        .is_match(v)
}

/// The value `VAR: v1.2.3` has in a workflow, as `1.2.3`.
fn wf_value(text: &str, var: &str) -> String {
    first_capture(text, &format!(r#"^ *{var}: *"?v?([0-9.]+)"?$"#))
}

struct Mise<'a> {
    text: &'a str,
    failed: Vec<String>,
}

impl Mise<'_> {
    fn shown(v: &str, none: &'static str) -> String {
        if v.is_empty() {
            none.to_string()
        } else {
            v.to_string()
        }
    }

    fn expect(&mut self, key: &str, wanted: &str, from: &str) {
        let got = mise_pin(self.text, key);
        if got != wanted {
            self.failed.push(format!(
                "mise.toml: {key} is '{}', {from} says {}",
                Self::shown(&got, "missing"),
                Self::shown(wanted, "nothing")
            ));
        }
    }

    fn exact(&mut self, key: &str) {
        let got = mise_pin(self.text, key);
        if !is_exact(&got) {
            self.failed.push(format!(
                "mise.toml: {key} is '{}', not an exact version",
                Self::shown(&got, "missing")
            ));
        }
    }
}

/// What the workflows say, for the pins of `mise.toml` to equal.
pub struct Workflows {
    pub ci: String,
    pub coder: String,
    pub release: String,
    pub docs_site: String,
    /// The refs after `hadolint/hadolint-action@` in every workflow, sorted and unique.
    pub hadolint_refs: Vec<String>,
}

/// `mise.toml`, the local toolchain: each version it names is the one the workflows use. Where a
/// workflow floats (`rust-toolchain@stable`, install-action with no version, cargo-deny-action@v2),
/// mise.toml must still name an exact version, never a range or "latest".
fn mise_problems(mise: &str, cargo_toml: &str, w: &Workflows) -> Vec<String> {
    let mut m = Mise {
        text: mise,
        failed: Vec::new(),
    };
    // The rust array: the first entry is the stable cargo runs, the second the MSRV toolchain.
    let entry = Regex::new(r#"^ *\{ version = "([^"]+)""#).expect("fixed");
    let mut in_array = false;
    let mut versions = Vec::new();
    for l in mise.lines() {
        if l.starts_with("rust = [") {
            in_array = true;
        } else if in_array && l.starts_with(']') {
            break;
        } else if in_array && let Some(c) = entry.captures(l) {
            versions.push(c[1].to_string());
        }
    }
    let rust_stable = versions.first().cloned().unwrap_or_default();
    let rust_msrv = versions.get(1).cloned().unwrap_or_default();
    if !is_exact(&rust_stable) {
        m.failed.push(format!(
            "mise.toml: the first rust is '{}', not an exact version",
            Mise::shown(&rust_stable, "missing")
        ));
    }
    let docs_rust = first_capture(&w.docs_site, r#"^ *toolchain: *"?([0-9.]+)"?$"#);
    if rust_msrv != docs_rust {
        m.failed.push(format!(
            "mise.toml: the second rust is '{}', docs-site.yml says {}",
            Mise::shown(&rust_msrv, "missing"),
            Mise::shown(&docs_rust, "nothing")
        ));
    }
    let msrv = first_capture(cargo_toml, r#"^rust-version = "([0-9.]+)"$"#);
    if !(rust_msrv == msrv || rust_msrv.starts_with(&format!("{msrv}."))) {
        m.failed.push(format!(
            "mise.toml: the second rust is '{rust_msrv}', Cargo.toml's rust-version is {}",
            Mise::shown(&msrv, "missing")
        ));
    }
    let toolchain_line = format!("dtolnay/rust-toolchain@{msrv}");
    if !w.ci.lines().any(|l| l.ends_with(&toolchain_line)) {
        m.failed.push(format!(
            "ci.yml: no job uses dtolnay/rust-toolchain@{msrv}, Cargo.toml's rust-version"
        ));
    }
    m.expect(
        "aqua:helm/helm",
        &wf_value(&w.coder, "HELM_VERSION"),
        "coder.yml (HELM_VERSION)",
    );
    m.expect(
        "aqua:helm/helm",
        &wf_value(&w.release, "HELM_VERSION"),
        "release.yml (HELM_VERSION)",
    );
    m.expect(
        "aqua:yannh/kubeconform",
        &wf_value(&w.coder, "KUBECONFORM_VERSION"),
        "coder.yml (KUBECONFORM_VERSION)",
    );
    let actionlint = first_capture(
        &w.ci,
        r"actionlint/v([0-9.]+)/scripts/download-actionlint\.bash",
    );
    m.expect(
        "aqua:rhysd/actionlint",
        &actionlint,
        "ci.yml (the actionlint job)",
    );
    // hadolint-action v3.1.0 runs hadolint 2.12.0 (its Dockerfile); a new action version moves both.
    if w.hadolint_refs != ["v3.1.0"] {
        m.failed.push(format!(
            "the workflows use hadolint-action '{}', mise.toml's hadolint pin is for v3.1.0",
            w.hadolint_refs.join(" ")
        ));
    }
    m.expect("aqua:hadolint/hadolint", "2.12.0", "hadolint-action v3.1.0");
    let node = Regex::new(r#"^ *node-version: *"?([0-9]+)"?$"#).expect("fixed");
    for (name, text) in [("ci.yml", &w.ci), ("docs-site.yml", &w.docs_site)] {
        let mut majors: Vec<String> = text
            .lines()
            .filter_map(|l| node.captures(l).map(|c| c[1].to_string()))
            .collect();
        majors.sort();
        majors.dedup();
        let first = majors.first().cloned().unwrap_or_default();
        m.expect("node", &first, &format!("{name} (node-version)"));
    }
    m.exact("aqua:nextest-rs/nextest/cargo-nextest");
    m.exact("github:taiki-e/cargo-llvm-cov");
    m.exact("aqua:EmbarkStudios/cargo-deny");
    m.failed
}

fn hadolint_refs(texts: &[String]) -> Vec<String> {
    let re = Regex::new(r"uses: *hadolint/hadolint-action@(\S+)").expect("fixed");
    let mut refs: Vec<String> = texts
        .iter()
        .flat_map(|t| {
            t.lines()
                .filter_map(|l| re.captures(l).map(|c| c[1].to_string()))
        })
        .collect();
    refs.sort();
    refs.dedup();
    refs
}

pub fn run() -> Result<()> {
    let rx = Rx::new();
    let mut failed: Vec<String> = Vec::new();
    // The table first, so a malformed floor is named before any pin is compared.
    let table = match read(TABLE) {
        Ok(t) => t,
        Err(_) => bail!("{TABLE} is missing: the pin check cannot read a floor without it"),
    };
    let rows = match validate_table(TABLE, &table) {
        Ok(r) => r,
        Err(bad) => {
            for b in &bad {
                eprintln!("{b}");
            }
            // The scan still runs on what was valid, so one run names everything.
            failed.push(format!("{TABLE}: {} problem(s)", bad.len()));
            let mut rows = Rows::new();
            for line in table.lines() {
                let f: Vec<&str> = line.split_whitespace().collect();
                if f.len() == 2 && !line.starts_with('#') && !rows.iter().any(|(a, _)| a == f[0]) {
                    rows.push((f[0].to_string(), f[1].to_string()));
                }
            }
            rows
        }
    };
    failed.extend(probe_failures(&rx, &rows));

    let mut files = files_with_ext(".github/workflows", "yml");
    files.extend(files_with_ext(".github/workflows", "yaml"));
    // A composite action of this repository carries pins of its own.
    let mut actions = files_with_ext(".github/actions", "yml");
    actions.extend(files_with_ext(".github/actions", "yaml"));
    actions.retain(|f| f.ends_with("/action.yml") || f.ends_with("/action.yaml"));
    actions.sort();
    files.extend(actions);
    let mut refs_seen = 0;
    for f in &files {
        let (n, refused) = scan_text(&rx, &rows, f, &read(f)?);
        refs_seen += n;
        for r in &refused {
            eprintln!("{r}");
        }
        if !refused.is_empty() {
            failed.push(format!("{f}: {} pin(s) refused", refused.len()));
        }
    }
    if refs_seen == 0 {
        failed.push("no uses: was read at all: the scan no longer matches the workflows".into());
    }

    match read("mise.toml") {
        Err(_) => failed.push("mise.toml is missing".into()),
        Ok(mise) => {
            let all: Vec<String> = files_with_ext(".github/workflows", "yml")
                .iter()
                .filter_map(|f| read(f).ok())
                .collect();
            let w = Workflows {
                ci: read(".github/workflows/ci.yml")?,
                coder: read(".github/workflows/coder.yml")?,
                release: read(".github/workflows/release.yml")?,
                docs_site: read(".github/workflows/docs-site.yml")?,
                hadolint_refs: hadolint_refs(&all),
            };
            for p in mise_problems(&mise, &read("Cargo.toml")?, &w) {
                eprintln!("{p}");
                failed.push(p);
            }
        }
    }

    if failed.is_empty() {
        println!(
            "every workflow action pin is at or above its recorded major ({TABLE}): {refs_seen} uses: read; mise.toml agrees with the workflows"
        );
        return Ok(());
    }
    bail!("workflow-pins: {} problem(s)", failed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Rows {
        validate_table(TABLE, "actions/checkout 7\ndtolnay/rust-toolchain -\n").unwrap()
    }

    #[test]
    fn the_probes_hold_on_a_small_table() {
        let f = probe_failures(&Rx::new(), &rows());
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn a_pin_below_its_floor_names_the_floor() {
        let e = check_ref(
            &Rx::new(),
            &rows(),
            "w.yml:3",
            "      - uses: actions/checkout@v4",
        )
        .unwrap_err();
        assert_eq!(
            e,
            "w.yml:3: actions/checkout@v4 is major 4, below the 7 recorded in tools/workflow-pins.txt"
        );
    }

    #[test]
    fn a_line_with_no_pin_reads_as_none() {
        assert_eq!(
            check_ref(&Rx::new(), &rows(), "w", "    run: echo uses: nothing"),
            Ok(false)
        );
    }

    #[test]
    fn a_table_names_every_bad_row() {
        let bad = validate_table("t", "a 1\nb x\nc\na 2\n").unwrap_err();
        assert_eq!(bad.len(), 3, "{bad:?}");
        assert!(bad[0].contains("neither a number nor -"));
        assert!(bad[1].contains("expected 'action major'"));
        assert!(bad[2].contains("recorded twice"));
    }

    #[test]
    fn mise_reads_both_forms_of_a_pin() {
        let m = "\"aqua:a/b\" = \"1.2.3\"\nnode = { version = \"26\", x = 1 }\n";
        assert_eq!(mise_pin(m, "aqua:a/b"), "1.2.3");
        assert_eq!(mise_pin(m, "node"), "26");
        assert_eq!(mise_pin(m, "other"), "");
    }

    #[test]
    fn a_workflow_value_loses_its_v_and_quotes() {
        assert_eq!(
            wf_value("  HELM_VERSION: \"v4.3.2\"\n", "HELM_VERSION"),
            "4.3.2"
        );
    }
}
