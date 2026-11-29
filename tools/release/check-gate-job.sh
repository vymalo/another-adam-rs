#!/bin/sh
# The job release.yml waits for exists in coder.yml.
#
#   sh tools/release/check-gate-job.sh        # from the repository root; ci.yml's `fmt` job runs it
#
# release.yml's gate polls the jobs API for a coder.yml job by its `name:` (the API offers nothing stabler) and
# passes only when that job succeeded on the tag's commit. When coder.yml split its image job in two (#675) and
# renamed it, the name release.yml waited for stopped existing, so no release could pass the gate (v0.8.0, run
# 46302009000). The name is a contract: this check reads it from release.yml's `JOB:` and fails when coder.yml has
# no job with exactly that `name:`.
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

job=$(sed -n 's/^[[:space:]]*JOB:[[:space:]]*//p' .github/workflows/release.yml)
case "$job" in
  '' ) echo "release.yml has no JOB: line naming the coder.yml job it waits for" >&2; exit 1 ;;
  *'
'*) echo "release.yml has more than one JOB: line; the gate waits for one job" >&2; exit 1 ;;
esac

# A job's `name:` is indented four spaces, directly under its id; a step's is deeper.
if ! grep -qxF "    name: $job" .github/workflows/coder.yml; then
  echo "release.yml waits for the coder.yml job named '$job', and coder.yml has no job with that name." >&2
  echo "Rename one to match the other: the name is a contract between the two files." >&2
  exit 1
fi
echo "coder.yml has the job '$job' that release.yml waits for"
