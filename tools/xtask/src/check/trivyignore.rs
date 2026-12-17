//! The expiry check of `.trivyignore`, run by `cargo xtask ci scan-image` before it scans.
//!
//! Each entry is `ID exp:YYYY-MM-DD`. An entry that expires within 30 days prints a GitHub `::warning`
//! annotation, so the reminder shows on the run before the finding fails the scan again. An entry that
//! has expired, or has no `exp:` date, prints `::error` and fails the check. The day in `exp:` is the
//! day the entry stops applying, as in Trivy. `TRIVYIGNORE_TODAY` (YYYY-MM-DD) replaces today's date,
//! for tests.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::root;

const WINDOW: i64 = 30;

/// Days since 1970-01-01 of a `YYYY-MM-DD` date (the civil-date algorithm), so no date tool is needed.
/// It reads the digits where they are and does not validate the date, as the awk it replaces did.
pub fn days(s: &str) -> i64 {
    let num = |a: usize, b: usize| s.get(a..b).and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
    let (mut y, m, d) = (num(0, 4), num(5, 7), num(8, 10));
    if m <= 2 {
        y -= 1;
    }
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The `YYYY-MM-DD` of a day count since 1970-01-01 (UTC).
pub fn civil(days: i64) -> String {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn today_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    civil(i64::try_from(secs / 86400).unwrap_or(0))
}

/// The lines the check prints for `text` on `today`, and whether any is an error.
pub fn check(text: &str, today: &str) -> (Vec<String>, bool) {
    let exp = Regex::new(r"^exp:[0-9]{4}-[0-9]{2}-[0-9]{2}$").expect("fixed");
    let now = days(today);
    let mut out = Vec::new();
    let mut bad = false;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let t = line.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let id = fields[0];
        let until = fields[1..]
            .iter()
            .filter(|f| exp.is_match(f))
            .map(|f| &f[4..])
            .next_back();
        let Some(until) = until else {
            out.push(format!(
                "::error file=.trivyignore,line={n},title=Trivy ignore without expiry::{id} has no exp:YYYY-MM-DD date"
            ));
            bad = true;
            continue;
        };
        let left = days(until) - now;
        if left <= 0 {
            out.push(format!(
                "::error file=.trivyignore,line={n},title=Trivy ignore expired::{id} expired on {until}: drop the entry or renew it with a new date and reason"
            ));
            bad = true;
        } else if left <= WINDOW {
            out.push(format!(
                "::warning file=.trivyignore,line={n},title=Trivy ignore expires soon::{id} expires on {until} ({left} days): re-check it, then drop or renew the entry"
            ));
        }
    }
    (out, bad)
}

/// Runs the check on `file` (default: `.trivyignore` at the root), printing as GitHub reads it.
pub fn run(file: Option<String>) -> Result<()> {
    let path = file.map_or_else(|| root().join(".trivyignore"), Into::into);
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("check-trivyignore: {} not found", path.display());
        std::process::exit(2);
    };
    let today = std::env::var("TRIVYIGNORE_TODAY")
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(today_utc);
    let (lines, bad) = check(&text, &today);
    for l in &lines {
        println!("{l}");
    }
    if bad {
        bail!("trivyignore: an entry has expired or has no date");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases of the shell test this replaces: (name, today, failed, text, entry).
    fn case(today: &str, entry: &str) -> (Vec<String>, bool) {
        check(&format!("# comment\n\n{entry}\n"), today)
    }

    #[test]
    fn a_far_expiry_is_silent() {
        assert_eq!(case("2026-12-16", "CVE-1 exp:2027-03-15"), (vec![], false));
    }

    #[test]
    fn thirty_one_days_left_is_silent_and_thirty_warns() {
        assert_eq!(case("2027-02-12", "CVE-1 exp:2027-03-15"), (vec![], false));
        let (out, bad) = case("2027-02-13", "CVE-1 exp:2027-03-15");
        assert!(!bad);
        assert_eq!(
            out,
            vec![
                "::warning file=.trivyignore,line=3,title=Trivy ignore expires soon::CVE-1 expires on 2027-03-15 (30 days): re-check it, then drop or renew the entry"
            ]
        );
    }

    #[test]
    fn one_day_left_warns() {
        let (out, bad) = case("2027-03-14", "CVE-1 exp:2027-03-15");
        assert!(!bad);
        assert!(out[0].contains("(1 days)"));
    }

    #[test]
    fn the_expiry_day_and_after_fail() {
        let (out, bad) = case("2027-03-15", "CVE-1 exp:2027-03-15");
        assert!(bad);
        assert!(out[0].starts_with(
            "::error file=.trivyignore,line=3,title=Trivy ignore expired::CVE-1 expired on 2027-03-15"
        ));
        assert!(case("2027-04-01", "CVE-1 exp:2027-03-15").1);
    }

    #[test]
    fn no_date_fails() {
        let (out, bad) = case("2026-12-16", "CVE-1");
        assert!(bad);
        assert!(out[0].contains("has no exp:"));
    }

    #[test]
    fn a_leap_day_counts() {
        let (out, bad) = case("2028-02-15", "CVE-1 exp:2028-02-29");
        assert!(!bad);
        assert!(out[0].contains("(14 days)"));
    }

    #[test]
    fn the_civil_date_algorithm_round_trips() {
        assert_eq!(days("1970-01-01"), 0);
        assert_eq!(days("2000-03-01"), 11017);
        for d in [-1000, 0, 11016, 20000, 25000] {
            assert_eq!(days(&civil(d)), d);
        }
    }

    #[test]
    fn the_repositorys_own_list_passes_today() {
        let text = std::fs::read_to_string(root().join(".trivyignore")).unwrap();
        assert!(!check(&text, "2026-12-16").1);
    }
}
