# The chart, image and cluster jobs of xtask

Part of [the commands](commands.md). These jobs check what is deployed: the coder's Helm chart, the built images, and
run pods on a real cluster. A job is a file under `tools/xtask/src/`, whose header says what it proves.

## The chart

They need helm 4 and no cluster.

| Command | What it does |
| --- | --- |
| `cargo xtask chart render-check [SECTION]` | What the coder's chart renders for each value, and what it refuses: the guarantees, the schemas and the goldens. One section runs alone. Needs helm 4. `coder.yml` job `helm`. |
| `cargo xtask chart render-goldens` | Writes `deploy/coder/tests/golden/*.yaml` from the chart. `coder.yml` job `helm` fails when they differ from the commit; `release sync` runs it. Needs helm 4. |
| `cargo xtask chart bump-tag VALUES TAG` | Sets `image.tag` of a values file, and nothing else, to `sha-<7 hex>` or `X.Y.Z`. Exit 2: another tag; 1: no `image.tag`. `coder.yml` jobs `bump-dry-run` and `bump`, and `release.yml`. |
| `cargo xtask chart config-check IMAGE` | The rendered `adam.yaml` passes `adam-agent config check` in the image (ADR 0099, slice C4). `ADAM_CHECK_BIN` names a binary instead. Needs helm and docker. `coder.yml` job `image`. |

## The images

They need docker. The tests of a running container also need `python3`, `curl` and a Postgres at `DATABASE_URL`.
`EXPECT_REVISION=<commit>` also checks the build argument `ADAM_BUILD_REVISION`.

| Command | What it does |
| --- | --- |
| `cargo xtask image static-smoke\|container-smoke\|agent-smoke IMAGE` | Smoke tests of the coder image: [docker/coder/README.md](../../../docker/coder/README.md). Need docker; the last two also need python3, curl and a Postgres. `coder.yml` job `image`, and `release.yml`. |
| `cargo xtask image agent-image-smoke IMAGE` | The same for the slim agent image, which has no shell. `agent.yml` and `release.yml`. |
| `cargo xtask image http-smoke BASE TOKEN` | The HTTP checks of a running adam-agent, which the smoke tests above run on each start. |

## A cluster

`run-pods` comes first: it makes what the next two jobs use. They need docker, kind, kubectl and helm, and a cluster of
Kubernetes 1.37 or later that kubectl points at. `NAMESPACE`, `KIND_NAME`, `IMAGE` and `TAG` can be set.

| Command | What it does |
| --- | --- |
| `cargo xtask cluster run-pods` | The chart's run pods, network policies, egress proxy and git sandbox on a kind cluster. It builds and loads the image the next two jobs use. Needs docker, kind, kubectl and helm. `ci.yml` job `run-pods`. |
| `cargo xtask cluster cache-isolation` | Two runs share no writable cache (ADR 0040). After `run-pods`, on the same cluster. `ci.yml` job `run-pods`. |
| `cargo xtask cluster person-mirrors` | Two people on one repository see only their own mirror. After `run-pods`, on the same cluster. `ci.yml` job `run-pods`. |
| `cargo xtask cluster git-in-run-pod [--sudo]` | What git can and cannot do in a run pod's mounts, with no cluster. Needs root (`--sudo`), unshare and setpriv. `ci.yml` job `run-pods`. |
