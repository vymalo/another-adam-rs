#!/usr/bin/env bash
# Broken or redundant intra-doc links, built twice: with every feature on (the documented build; some docs link to
# items that exist only behind a feature) and with the default features (a link to a feature-gated item must not
# be written as a link there; #249).
set -euo pipefail
cd "$(dirname "$0")/../.."

export RUSTDOCFLAGS='-D warnings'
cargo doc --workspace --no-deps --all-features --locked
cargo doc --workspace --no-deps --locked
echo "rustdoc: no warning with all features, none with the default features"
