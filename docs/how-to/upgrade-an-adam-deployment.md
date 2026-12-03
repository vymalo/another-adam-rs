# Upgrade an adam deployment

For agents: [the evidence and the commands](../../.agents/docs/how-to/upgrade-an-adam-deployment.md)

You run the coder (or a folder agent) on Kubernetes and want a newer build. This page is the path for a person. It covers what to
read first, what can bite, how the new image reaches the pods, and how the database follows. It does not cover moving a
Rust program's git dependency on adam. That is the `adam-upgrade` skill
([`SKILL.md`](../../.agents/skills/adam-upgrade/SKILL.md)), whose steps this page follows for a deployment.

## How the tag moves

There are two kinds of tag. A **release** is `X.Y.Z`: the image `ghcr.io/vymalo/another-adam-rs/coder:X.Y.Z` and the
chart `oci://ghcr.io/vymalo/another-adam-rs/charts/coder` at the same version, signed, with a changelog
([Deploy and check a release](releases.md)). A **development** image is `sha-<7>`, the first seven characters of a
commit of `main` ([how a change reaches the chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#how-a-change-reaches-the-chart)). CI pushes it
only after its smoke tests pass, then commits `chore(deploy): bump coder to sha-<7>` to the chart's `image.tag`. A
deployment moves in one of three ways:

| You | The tag moves when |
|---|---|
| pin a release, `X.Y.Z@sha256:<digest>` (production) | you change the pin, after you have read the changelog between the two versions |
| render the chart from `main` | the bump commit lands: the next `helm upgrade` takes it, so you have not chosen the moment |
| pin a `sha-<7>` in your own values | you change that line, after you have read what is between the old and the new commit |

A deployment you care about pins; production pins a release. Between two releases, `CHANGELOG.md` lists what changed;
between two commits, the history, the decisions and the READMEs do. A new package on the registry is private until its owner publishes it:
check an anonymous pull before you point a deployment at it.

## The steps

```mermaid
sequenceDiagram
    autonumber
    participant P as You
    participant G as ghcr.io and the repository
    participant H as helm
    participant K as Kubernetes
    participant D as Database

    P->>K: which tag runs now (A)
    P->>G: pick B: a release, or a commit of main whose image exists
    P->>G: read what changed from A to B: commits with !, the decisions, the READMEs
    P->>P: take a database backup, fix what the table below says
    P->>H: helm template with the new tag and your values
    H-->>P: the render, or a refusal that names a value
    P->>H: helm upgrade --install
    H->>K: new pod template
    K->>K: SIGTERM to the old pod, up to 120 s to finish its steps
    K->>D: the new pod starts and migrates the store
    D-->>K: schema at the new version, or already there
    K-->>P: pods Ready
    P->>K: read the agent card, send one task
```

1. **Name A and B.** A is the tag running now. B is a release ([Deploy and check a release](releases.md)) or a commit of
   `main` whose image exists. Not every commit has one, and a commit whose subject only says
   `chore(deploy): bump coder` changes nothing itself. Between two releases, read `CHANGELOG.md` first.
2. **Read what changed.** Look at the commits between A and B that touch `deploy`, `docker`, `bin`, `crates` and
   `docs/decisions`. A subject with `!` says it breaks. The pages that change with the code are
   [the chart](../../deploy/coder/README.md), [Deploy the coder](deploy-the-coder.md),
   [environment variables](../reference/environment.md) and the README of the crate you touch. Runtime behaviour (leases, claims, A2A
   states) can change with no compile error, so read the decision a commit cites.
3. **Back up the database.** The chart makes none ([known risks](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#known-risks)), and a database
   migration is not reversed by an older image (below).
4. **Render before you roll.** `helm template` on your own values fails on a combination the new chart refuses,
   where a rollout would crash-loop the pods.
5. **Roll and verify.** `helm upgrade --install`, then check [Verify](deploy-the-coder.md#verify). The agent
   card says which build answers: its `version` is `<crate version>+<first 7 of the commit>`
   ([ADR 0028](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0028-the-card-says-which-build-answers.md)). Send one task.

## What can need your hand

| Your release | Do before you move `image.tag` |
|---|---|
| `github.auth: app` without `runPods.enabled` | turn run pods on, or accept the risk for now: [Upgrading an App deployment](deploy-the-coder.md#upgrading-an-app-deployment). The render fails, and the running pods stay |
| a deployment that signs model calls (a turn key, or `RUN_CERT_*`), or a `Prompt-Statement` | **removed, no replacement setting** (the owner's decision of 2026-12-03): every `TURN_*` and `RUN_CERT_*` setting is exit 78, the image `coder-signed` and the `run-signer` sidecar are gone, and the chart refuses `turnSigning`, `turnSigningKey` and `image.signedRepository`. A model call now carries the person's `Prompt-User-Signature` and `Prompt-Binding`, taken from the `{"user", "binding"}` entry of `prompt-statement/v1`; an entry with a `statement` member is refused. The gateway checks the pair. Remove the settings and point the image at `coder` ([model calls](../reference/environment/04-a2a-features-signing-traces-and-notifications.md#model-calls-carry-the-persons-signature-not-adams)) |
| `DEVCONTAINER_RUNTIME=podman` in `config.extraEnv` | remove it and `CONTAINER_HOST`: the coder exits 78 otherwise ([the devcontainer variables](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#upgrading-from-the-devcontainer-variables)) |
| run pods on | the coder rolls once. Run pods made before the egress proxy have no way out until the idle sweep replaces them: [The egress proxy](egress-and-run-pod-network.md#upgrading) |
| run pods on, from a chart that gave run pods the model key | move the pod template and the coder pin together ([the git sandbox](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-git-sandbox)) |
| a release installed with chart 0.4.x or earlier | delete the StatefulSet once, keeping its pods: `kubectl delete statefulset <release>-coder --cascade=orphan`, then `helm upgrade`. Without `--cascade=orphan` the pods stop ([workspace placement](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#workspace-placement)) |
| the expand release of the run-state change ([ADR 0055](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0055-a-runs-state-is-a-head-and-an-append-only-transcript.md)) | the contract release is a deploy boundary, not an ordinary upgrade: [the contract release](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#the-contract-release-a-one-time-window) |
| `topology: split` | one `helm upgrade` rolls the front and the worker together. [Deploy the coder](deploy-the-coder.md) asks, for the release that added `child-sessions/v1`, for the workers before the control plane; whether one upgrade meets that is *unverified* |
| a release from before the settings became a file ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)) | nothing in your values file changes, but the pod's settings move from its environment to the `<release>-config` ConfigMap, so `kubectl describe` no longer shows them: read them with `kubectl exec <pod> -- adam-coder config print --sources`. `config.extraEnv` still wins over the file. A platform that renders the chart regenerates its goldens ([the chart README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#settings-are-a-file)) |
| a value the chart no longer reads (`config.opencodeModel`) | left in your file it changes nothing, and `NOTES.txt` says so: delete it |

## What the database does

Finished runs older than 90 days are deleted by default (`RUN_RETENTION_DAYS`; [environment](../reference/environment.md)).
An upgrade does not change that. A run you want to keep needs the variable set to `off` first.

Every process runs the store's `migrate` at start, whatever its role, so the first new pod migrates and the others find nothing to do. A migration is
idempotent and takes a lock, so several replicas starting together are safe. It writes a `schema_version` row and **only raises
it**. If the store cannot be reached the pod exits 69; a migration that fails exits by its error's class
([exit codes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#exit-codes)).

| Store | Schema version today |
|---|---|
| PostgreSQL | 6 |
| MongoDB | 5 |
| SQLite | 1, and a file stamped newer than the binary is refused |

**A rollback is not the reverse of an upgrade.** An older image leaves the schema where it is. It may start, and it may
not read what the newer one wrote. The one case the docs spell out: a run committed under the contract release
can only be read by a binary that knows it. The older one fails it. Treat a rollback past a schema bump as unsafe.
The backup is the way back (*unverified* beyond that case).

## The pod's life during a rollout

```mermaid
stateDiagram-v2
    [*] --> Serving: pod Ready
    Serving --> Draining: SIGTERM
    Draining --> Stopped: the steps in hand commit, within 120 s
    Draining --> Killed: SIGKILL after the grace period
    Killed --> Stopped: the cut step is taken over once its lease expires
    Stopped --> [*]
    [*] --> Starting: the new pod
    Starting --> Migrating: the database answers
    Starting --> [*]: exit 69, the database is unreachable
    Migrating --> Ready: the schema is current
    Migrating --> [*]: exit by the error's class
    Ready --> Serving
```

A rollout loses no run. A run is durable. A step that was cut short is run again from the last commit, as its
journal says. A tool must therefore be safe to repeat ([the worker](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-worker-claim-step-journal-commit)).
The lease is 30 seconds by default, so another worker takes a cut step within about that time.
If a run seems stuck afterwards, [read its state](read-a-stuck-run.md).
