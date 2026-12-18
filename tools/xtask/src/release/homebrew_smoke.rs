//! Installs adam-agent through Homebrew from a formula built out of a published release's
//! checksums, and runs it.
//!
//! `cargo xtask release homebrew-smoke <version> <SHA256SUMS> <Cargo.toml>`
//!
//! The formula is the one the tap would get (`tools/release/write-homebrew-formula.mjs`), put in a
//! throwaway local tap: Homebrew installs only from taps. It downloads the archive of this machine
//! from the release, checks its SHA-256, runs the formula's own `test do` (`adam-agent --version`)
//! and then the installed binary. Needs brew and node.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::util::{Cmd, root};

const TAP: &str = "local/adam-smoke";
/// Where the runner images that ship Homebrew put it, when it is not on `PATH`.
const PREFIXES: [&str; 3] = ["/home/linuxbrew/.linuxbrew", "/opt/homebrew", "/usr/local"];

/// The `PATH` and `HOMEBREW_PREFIX` the Homebrew commands run with.
#[derive(Debug, PartialEq)]
struct BrewEnv {
    path: String,
    prefix: Option<String>,
}

/// The first executable `name` on a `PATH`-style list.
fn which_in(name: &str, path: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

/// Homebrew on `path`, or else in one of the usual prefixes (`brew shellenv`'s PATH and prefix).
fn brew_env(path: &str, exists: impl Fn(&Path) -> bool) -> Option<BrewEnv> {
    if std::env::split_paths(path).any(|d| exists(&d.join("brew"))) {
        return Some(BrewEnv {
            path: path.to_string(),
            prefix: None,
        });
    }
    PREFIXES
        .iter()
        .find(|prefix| exists(&Path::new(prefix).join("bin/brew")))
        .map(|prefix| BrewEnv {
            path: format!("{prefix}/bin:{prefix}/sbin:{path}"),
            prefix: Some((*prefix).to_string()),
        })
}

/// What `adam-agent --version` must say.
fn want_version(version: &str) -> String {
    format!("adam-agent {version}")
}

fn brew(env: &BrewEnv, args: &[&str]) -> Cmd {
    let mut c = Cmd::new("brew")
        .env("PATH", &env.path)
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .env("HOMEBREW_NO_ANALYTICS", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1")
        .args(args);
    if let Some(prefix) = &env.prefix {
        c = c.env("HOMEBREW_PREFIX", prefix);
    }
    c
}

pub fn run(version: &str, sums: &str, cargo_toml: &str) -> Result<()> {
    let path = std::env::var("PATH").unwrap_or_default();
    let Some(env) = brew_env(&path, |p| p.is_file()) else {
        bail!("no brew on this runner");
    };
    brew(&env, &["tap-new", "--no-git", TAP]).run_quiet()?;
    let dir = brew(&env, &["--repository", TAP]).output()?;
    let dir = dir.trim();
    Cmd::new("node")
        .arg(root().join("tools/release/write-homebrew-formula.mjs"))
        .args(["--no-readme", dir, version, sums, cargo_toml])
        .run()?;

    let formula = format!("{TAP}/adam-agent");
    brew(&env, &["install", &formula]).run()?;
    brew(&env, &["test", &formula]).run()?;
    let agent = || {
        let prog = which_in("adam-agent", &env.path)
            .map_or_else(|| "adam-agent".to_string(), |p| p.display().to_string());
        Cmd::new(prog).env("PATH", &env.path)
    };
    let out = agent().arg("--version").output()?;
    let out = out.trim_end_matches('\n');
    println!("{out}");
    let want = want_version(version);
    if out != want {
        bail!("adam-agent --version says '{out}', want '{want}'");
    }
    // Startup, not just the version: no configuration is a configuration error (78), not a crash or a hang.
    let code = agent().env_clear().env("PATH", &env.path).capture()?.code;
    if code != Some(78) {
        bail!(
            "adam-agent with no configuration exited {}, want 78",
            code.map_or_else(|| "on a signal".to_string(), |c| c.to_string())
        );
    }
    brew(&env, &["uninstall", &formula]).run()?;
    // `|| true`: the tap going away is a courtesy.
    let _ = brew(&env, &["untap", TAP]).capture();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_line_names_the_binary() {
        assert_eq!(want_version("0.6.0"), "adam-agent 0.6.0");
    }

    #[test]
    fn brew_on_the_path_is_used_as_it_is() {
        let env = brew_env("/usr/bin:/bin", |p| p == Path::new("/bin/brew")).unwrap();
        assert_eq!(
            env,
            BrewEnv {
                path: "/usr/bin:/bin".into(),
                prefix: None
            }
        );
    }

    #[test]
    fn brew_in_a_usual_prefix_is_put_on_the_path_first() {
        let env = brew_env("/usr/bin", |p| p == Path::new("/opt/homebrew/bin/brew")).unwrap();
        assert_eq!(env.path, "/opt/homebrew/bin:/opt/homebrew/sbin:/usr/bin");
        assert_eq!(env.prefix.as_deref(), Some("/opt/homebrew"));
    }

    #[test]
    fn the_first_usual_prefix_wins_and_no_brew_is_none() {
        let both = |p: &Path| {
            p == Path::new("/home/linuxbrew/.linuxbrew/bin/brew")
                || p == Path::new("/opt/homebrew/bin/brew")
        };
        assert_eq!(
            brew_env("", both).unwrap().prefix.as_deref(),
            Some("/home/linuxbrew/.linuxbrew")
        );
        assert_eq!(brew_env("/usr/bin", |_| false), None);
    }

    #[test]
    fn a_program_is_found_on_the_given_path_only() {
        let dir = crate::util::TempDir::new("which").unwrap();
        let bin = dir.path().join("tool");
        std::fs::write(&bin, "").unwrap();
        let path = format!("/nonexistent:{}", dir.path().display());
        assert_eq!(which_in("tool", &path), Some(bin));
        assert_eq!(which_in("other", &path), None);
        assert_eq!(which_in("tool", "/nonexistent"), None);
    }
}
