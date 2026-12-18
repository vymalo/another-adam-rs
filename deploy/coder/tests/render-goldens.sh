#!/bin/sh
# Write the five goldens of tests/golden/ from the chart, with the values render-check.sh compares each
# against. A release moves the chart's version and appVersion, which are in two labels of every object
# and, through them, in the checksums of the ConfigMaps a pod reads, so release-please.yml runs this on
# the release branch (cargo xtask release sync, ADR 0084). Run it by hand only for a deliberate change to a
# render, and read the diff: render-check.sh is what says the goldens are right.
#
#   sh deploy/coder/tests/render-goldens.sh       (from the repository root; needs helm 4)
set -eu

chart="$(dirname "$0")/.."
golden="$chart/tests/golden"
render() { helm template coder "$chart" --namespace coder-ns --set image.tag=sha-abc1234 "$@"; }

render > "$golden/combined.yaml"
render --set runPods.enabled=true > "$golden/run-pods.yaml"
render --set topology=split --set 'a2a.push.allowedUrls={hooks.example.com}' \
  --set a2a.cardSigning.secretName=coder-card-key > "$golden/a2a-split.yaml"
render --set 'cache.allowedClaims={shared-cache}' --set runPods.enabled=true > "$golden/cache.yaml"
render --set database.pool.maxConnections=40 --set database.pool.minConnections=0 \
  --set database.pool.acquireTimeoutMs=5000 --set database.pool.idleTimeoutMs=60000 \
  --set database.pool.maxLifetimeMs=1800000 --set database.statementTimeoutMs=0 \
  --set database.directUrlSecret.name=coder-db-direct > "$golden/database-pool.yaml"
echo "render-goldens: wrote combined, run-pods, a2a-split, cache and database-pool"
