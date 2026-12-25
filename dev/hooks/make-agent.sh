#!/bin/sh
# Makes the coder's folder for the hooks scenario (ADR 0050): a copy of the shipped folder
# (`crates/adam-coder/agent`) whose root lists the `audit` plugin the coder registers, so
# `cargo xtask dev e2e hooks` can read the audit line of a refused call. Nothing else differs, and nothing is
# copied into the repository: the copy is made at the moment of the run, so it cannot drift.
#
#   CODER_AGENT_DIR=$(sh dev/hooks/make-agent.sh) docker compose -f compose.yaml \
#     -f dev/compose.hooks.yaml --profile app up -d --build --wait coder ...
#
# With no argument it makes a directory under `$TMPDIR` and prints its path; with one it uses that
# empty or absent directory. The folder is readable by the coder's user (uid 10001), as compose.yaml
# asks. The file that names the plugin is checked: a shipped folder that no longer starts with
# `name: coder` in its front matter is an error here, not a stack that silently runs no audit.
set -eu

cd "$(dirname "$0")/../.."

out=${1:-$(mktemp -d)}
mkdir -p "$out"
if [ -n "$(ls -A "$out")" ]; then
  echo "make-agent.sh: $out is not empty" >&2
  exit 1
fi
cp -R crates/adam-coder/agent/. "$out/"

instructions=$out/instructions.md
[ -f "$instructions" ] || instructions=$out/agent/instructions.md
if [ ! -f "$instructions" ]; then
  echo "make-agent.sh: no instructions.md in the shipped folder" >&2
  exit 1
fi
if [ "$(grep -c '^name: coder$' "$instructions")" != 1 ]; then
  echo "make-agent.sh: expected one line 'name: coder' in $instructions" >&2
  exit 1
fi
sed 's/^name: coder$/name: coder\nplugins: [audit]/' "$instructions" > "$instructions.new"
mv "$instructions.new" "$instructions"
chmod -R a+rX "$out"
printf '%s\n' "$out"
