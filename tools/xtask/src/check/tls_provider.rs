//! A host that installs its own TLS provider builds adam-model-openai, adam-model-responses,
//! adam-model-anthropic and adam-model-oauth with `--no-default-features`: none may then link
//! aws-lc-rs. adam-engine is checked over its normal dependencies (the embedded set); its example's
//! dev-dependency on adam-model-responses is the host's own choice. `self-test` plants the feature
//! and expects a failure.

use anyhow::{Result, bail};
use clap::ValueEnum;

use crate::util::{Cmd, FileGuard};

const PACKAGES: [&str; 5] = [
    "adam-model-openai",
    "adam-model-responses",
    "adam-model-anthropic",
    "adam-model-oauth",
    "adam-engine",
];
const OPENAI_MANIFEST: &str = "crates/adam-model-openai/Cargo.toml";

#[derive(Clone, Copy, Default, ValueEnum)]
pub enum Mode {
    /// Build each package without its defaults and look for aws-lc-rs in its tree
    #[default]
    Check,
    /// Plant aws-lc-rs back in adam-model-openai and expect the check to fail
    SelfTest,
}

/// The dependency edges to follow: adam-engine over its normal dependencies too.
fn edges(pkg: &str) -> &'static str {
    if pkg == "adam-engine" {
        "features,normal"
    } else {
        "features"
    }
}

/// `cargo tree -i aws-lc-rs` prints one of these two when nothing in the tree depends on it.
fn holds_none(tree_output: &str) -> bool {
    tree_output.contains("did not match any packages") || tree_output.contains("nothing to print")
}

/// The manifest of adam-model-openai with aws-lc-rs brought back: its default feature emptied (the
/// provider is no longer the default) and a `reqwest` dependency that asks for rustls.
fn plant_aws_lc(manifest: &str) -> String {
    let mut removed = false;
    let mut out = String::new();
    for line in manifest.lines() {
        if line.starts_with("default = [\"aws-lc\"]") {
            out.push_str("default = []\n");
        } else if line.starts_with("[dependencies]") {
            out.push_str(
                "[dependencies]\nreqwest = { workspace = true, features = [\"rustls\"] }\n",
            );
        } else if !removed && line.starts_with("reqwest.workspace = true") {
            removed = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Whether every package is clear. A build that fails is an error. With `say`, the verdict of each
/// package is printed.
fn check(say: bool) -> Result<bool> {
    let mut clear = true;
    for p in PACKAGES {
        Cmd::new("cargo")
            .args(["build", "-p", p, "--locked", "--no-default-features"])
            .run_quiet()?;
        let out = Cmd::new("cargo")
            .args(["tree", "-p", p, "--locked", "--no-default-features", "-e"])
            .arg(edges(p))
            .args(["-i", "aws-lc-rs"])
            .capture()?
            .combined();
        if holds_none(&out) {
            if say {
                println!("tls-provider: {p} holds no aws-lc-rs without its defaults");
            }
        } else {
            if say {
                eprintln!("tls-provider: {p} links aws-lc-rs without its defaults:");
                for line in out.lines().take(20) {
                    eprintln!("{line}");
                }
            }
            clear = false;
        }
    }
    Ok(clear)
}

fn self_test() -> Result<()> {
    let guard = FileGuard::new(OPENAI_MANIFEST)?;
    guard.write(&plant_aws_lc(&guard.original()))?;
    if check(false)? {
        bail!("tls-provider: self-test: the check passed with aws-lc-rs planted");
    }
    println!("tls-provider: self-test: the check fails when aws-lc-rs returns");
    Ok(())
}

pub fn run(mode: Mode) -> Result<()> {
    match mode {
        Mode::Check => {
            if check(true)? {
                Ok(())
            } else {
                bail!("tls-provider: a package links aws-lc-rs without its defaults")
            }
        }
        Mode::SelfTest => self_test(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_is_read_over_its_normal_dependencies_too() {
        assert_eq!(edges("adam-engine"), "features,normal");
        assert_eq!(edges("adam-model-openai"), "features");
    }

    #[test]
    fn an_empty_tree_is_clear_and_a_path_is_not() {
        assert!(holds_none(
            "error: package ID specification `aws-lc-rs` did not match any packages\n"
        ));
        assert!(holds_none("warning: nothing to print.\n"));
        assert!(!holds_none(
            "aws-lc-rs v1.0.0\n└── rustls v0.23.0\n    └── reqwest v0.12.0\n"
        ));
        assert!(!holds_none(""));
    }

    #[test]
    fn planting_empties_the_default_and_adds_reqwest_with_rustls() {
        let manifest = "[package]\nname = \"x\"\n\n[features]\ndefault = [\"aws-lc\"]\naws-lc = []\n\n[dependencies]\nreqwest.workspace = true\nserde.workspace = true\n";
        let planted = plant_aws_lc(manifest);
        assert!(planted.contains("\ndefault = []\n"));
        assert!(!planted.contains("default = [\"aws-lc\"]"));
        assert!(
            planted.contains(
                "[dependencies]\nreqwest = { workspace = true, features = [\"rustls\"] }\n"
            )
        );
        // The plain `reqwest.workspace = true` line goes; the others stay.
        assert!(!planted.contains("reqwest.workspace = true"));
        assert!(planted.contains("serde.workspace = true"));
    }

    #[test]
    fn only_the_first_plain_reqwest_line_is_removed() {
        let manifest = "[dependencies]\nreqwest.workspace = true\n[dev-dependencies]\nreqwest.workspace = true\n";
        let planted = plant_aws_lc(manifest);
        assert_eq!(planted.matches("reqwest.workspace = true").count(), 1);
    }

    #[test]
    fn the_real_manifest_carries_what_the_plant_rewrites() {
        let text = crate::util::read(OPENAI_MANIFEST).unwrap();
        assert!(text.contains("\n[dependencies]\n"));
        assert!(
            text.lines()
                .any(|l| l.starts_with("default = [\"aws-lc\"]"))
        );
        assert!(
            text.lines()
                .any(|l| l.starts_with("reqwest.workspace = true"))
        );
    }
}
