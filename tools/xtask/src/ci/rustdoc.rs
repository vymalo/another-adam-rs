//! Broken or redundant intra-doc links, built twice: with every feature on (the documented build;
//! some docs link to items that exist only behind a feature) and with the default features (a link
//! to a feature-gated item must not be written as a link there).

use anyhow::Result;

use crate::util::Cmd;

fn doc(all_features: bool) -> Cmd {
    let mut c = Cmd::new("cargo").env("RUSTDOCFLAGS", "-D warnings").args([
        "doc",
        "--workspace",
        "--no-deps",
    ]);
    if all_features {
        c = c.arg("--all-features");
    }
    c.arg("--locked")
}

pub fn run() -> Result<()> {
    doc(true).run()?;
    doc(false).run()?;
    println!("rustdoc: no warning with all features, none with the default features");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_builds_differ_only_in_all_features() {
        assert_eq!(
            doc(true).line(),
            "+ cargo doc --workspace --no-deps --all-features --locked"
        );
        assert_eq!(
            doc(false).line(),
            "+ cargo doc --workspace --no-deps --locked"
        );
    }
}
