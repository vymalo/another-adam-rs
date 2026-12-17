//! Every crate documents itself: it has a `README.md`, updated in the same change as any change to
//! its public API, environment variables or tests. Each missing one prints a GitHub annotation.

use anyhow::{Result, bail};

use crate::util::root;

/// The crate folders (`crates/*` and `bin/*` that hold a `Cargo.toml`) without a `README.md`.
pub fn missing(base: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    for parent in ["crates", "bin"] {
        let Ok(rd) = std::fs::read_dir(base.join(parent)) else {
            continue;
        };
        let mut dirs: Vec<_> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        dirs.sort();
        for d in dirs {
            let dir = base.join(parent).join(&d);
            if dir.join("Cargo.toml").is_file() && !dir.join("README.md").is_file() {
                out.push(format!("{parent}/{d}"));
            }
        }
    }
    out
}

pub fn run() -> Result<()> {
    let gone = missing(&root());
    for dir in &gone {
        println!("::error file={dir}/Cargo.toml::{dir} has no README.md");
    }
    if gone.is_empty() {
        println!("every crate has a README.md");
        return Ok(());
    }
    bail!("crate-readmes: {} crate(s) without a README.md", gone.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn a_crate_without_a_readme_is_named() {
        let t = TempDir::new("readmes").unwrap();
        for (d, readme) in [("crates/a", true), ("crates/b", false), ("bin/c", false)] {
            let p = t.path().join(d);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("Cargo.toml"), "").unwrap();
            if readme {
                std::fs::write(p.join("README.md"), "").unwrap();
            }
        }
        // A folder with no manifest is not a crate.
        std::fs::create_dir_all(t.path().join("crates/not-a-crate")).unwrap();
        assert_eq!(missing(t.path()), vec!["crates/b", "bin/c"]);
    }
}
