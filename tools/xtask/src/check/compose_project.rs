//! Two checkouts must get two compose project names: `compose.yaml` pins no `name:`, so Compose
//! derives the project from the checkout's directory. Needs `docker compose`.

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{Cmd, TempDir, root};

/// The project name in `docker compose config --format json` output.
pub fn project_name(json: &str) -> String {
    let re = Regex::new(r#"^  "name": "(.*)",?$"#).expect("fixed");
    json.lines()
        .find_map(|l| re.captures(l).map(|c| c[1].to_string()))
        .unwrap_or_default()
}

pub fn run() -> Result<()> {
    let compose = root().join("compose.yaml");
    let text = std::fs::read_to_string(&compose)?;
    if text.lines().any(|l| l.starts_with("name:")) {
        bail!("compose.yaml pins a project name; remove the top-level 'name:'");
    }
    let tmp = TempDir::new("compose-project")?;
    let mut names = Vec::new();
    for w in ["a", "b"] {
        let dir = tmp.path().join(format!("wt-{w}"));
        std::fs::create_dir_all(&dir)?;
        std::fs::copy(&compose, dir.join("compose.yaml"))?;
        let json = Cmd::new("docker")
            .args(["compose", "config", "--format", "json"])
            .dir(&dir)
            .output_quiet()
            .unwrap_or_default();
        names.push(project_name(&json));
    }
    let (a, b) = (&names[0], &names[1]);
    if a.is_empty() || a == b {
        bail!("two checkouts gave project names '{a}' and '{b}'");
    }
    println!("ok: two checkouts give '{a}' and '{b}'");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_the_top_level_key() {
        let json =
            "{\n  \"name\": \"wt-a\",\n  \"services\": {\n    \"x\": {\n      \"name\": \"no\"\n";
        assert_eq!(project_name(json), "wt-a");
    }

    #[test]
    fn no_name_reads_as_empty() {
        assert_eq!(project_name("{}"), "");
    }
}
