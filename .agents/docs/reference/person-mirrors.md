# A mirror for each person

For the crate: [`adam-workspace`](../../../crates/adam-workspace/README.md). This is the section of its README that
described the API in full, moved here so the README stays under the word cap. The decision is ADR 0041, the amendment on
decision 3 (issue 122); the coder's side is in [`adam-coder`](../../../crates/adam-coder/README.md).

A deployment that verifies people (`PERSON_MODE` is not `off`) keeps one mirror for each person and repository. Two people
on one repository then cannot read each other's unpushed `agent/*` branches, objects or `worktrees/` directories. A run pod
mounts only the mirror its own slots are in ([`adam-env-kubernetes`](../../../crates/adam-env-kubernetes/README.md)).

| API | What it does |
|---|---|
| `PersonLabel::from_pseudonym(&str)` | The label of the person whose pseudonym (`sub` of the verified assertion, 43 characters of base64url) it is: `p-` and the unpadded base64url of `SHA-256("adam-rs/mirror-person/v1" 0x00 pseudonym)`. Another shape of pseudonym is `Invalid` (and the text does not repeat it). The label is **not** the pseudonym: a path or a log line that names it never carries the pseudonym. Its `Debug` prints nothing |
| `Workspaces::with_person_mirrors()` | The deployment keeps a mirror for each person: a handle with no person makes and opens no mirror (`NoPerson`). Call it right after `Workspaces::new` |
| `Workspaces::for_person(Option<&PersonLabel>)` | The handle of one person: its mirrors are `git/p-<label>/<host>/<owner>/<repo>.git`. `None` is the handle of no person. Without `with_person_mirrors` it returns the shared handle whatever the person |
| `Workspaces::keeps_person_mirrors()` | Whether `with_person_mirrors` was called |
| `RunWorkspace::workspaces()` | The handle the run works in, for the calls that are not about a slot (`default_branch`, `remote_is_empty`, `initialize_empty`) |
| `Workspaces::sweep_idle_mirrors(idle)` | Removes every mirror, shared or a person's, unused for `idle`, and returns a `MirrorSweep` (`removed`, `in_use`, `fresh`, `failed`). See [the sweep](#the-sweep-of-idle-mirrors) |
| `MirrorScope` (`Shared`, `Person`, `NoPerson`) | Closed: whose mirrors a handle makes and opens. `RepoLocation::mirror_relative_in(&MirrorScope)` is the path |

Rules, each held by a test in `tests/person_mirrors.rs`:

* **No fallback.** A handle with no person refuses with `NoPerson`. So does a pseudonym that is not 43 characters of
  base64url (`Invalid`). The cases: `optional` mode and a message with no assertion, and facts that are not a person's. The
  refusal comes before any directory, process or credential exists. The shared mirror is never used.
* **A slot records its mirror.** The slot's metadata names the person's label (`person`; absent for the shared mirror). A handle
  opens a slot only in its own scope: another's is `Conflict`, and `slot_for` and the adoption of a conversation's slot do not
  see it. A person's handle therefore never opens a slot made before this change, in the shared mirror. The person's run makes
  a slot of its own, and the old one waits for the sweep. The sweep (`remove`, `remove_if_pushed`) needs no person and works
  on every mirror.
* **The first fetch is a fresh clone.** A person's mirror is never seeded from another's: it holds only what the host serves
  that person's token.
* **No new required method** on a trait. The new `WorkspaceError::NoPerson` is `Unauthenticated`; the enum is `non_exhaustive`.

## In the chart (`deploy/coder`)

The chart has no value for the mode: set `PERSON_MODE` in `config.extraEnv`. It has no mount of its own for a person either. The run pod
template mounts the work volume once, whole. The coder replaces that mount when it makes the pod. The new mounts are `subPath` mounts of
the run's directory, each slot and the git directories of each worktree. With the mode on, those git directories are under the slot's own
`git/p-<label>/`. So a pod holds its own person's mirror and nothing of another's, and the chart's render is the same with the mode on and off.
The admission policy checks the volume's claim and not its `subPath`s: which directories a pod gets is the coder's decision alone.
Two checks hold this. `render-check.sh` fails if the template names a git directory or mounts the volume in parts.
[`kind-person-mirrors.sh`](../../../deploy/coder/tests/kind-person-mirrors.sh) shows, on a cluster, two people on one repository each seeing only
their own mirror, and a run with no verified person refused.

### Storage for the chart

A mirror is a full bare clone, one for each person and repository, made on that person's first run and kept. The janitor removes an
idle one only when `config.mirrorIdleTtl` is set ([below](#the-sweep-of-idle-mirrors)); it is off by default. The old shared mirrors go the
same way, or stay until the operator removes `git/<host>/`. To size `workspace.sharedVolume.size` (or `persistence.size`):

* Add the size of each repository once for each person who works on it. Ten people on two repositories of 1 GiB each is about 20 GiB of mirrors.
* Add the worktrees of the runs in flight (one checkout each) and the scratch the runs make.
* While moving to the mode, add one more copy of each repository: the old shared mirrors stay until the operator removes them.
* Watch the volume's use and grow the claim before it fills: `DiskBudget` refuses a new mirror when the root is full, and the run then fails.

## The sweep of idle mirrors

Off by default. `MIRROR_IDLE_TTL` (`coder.workspace.mirror_idle_ttl` in `adam.yaml`, `config.mirrorIdleTtl` in the chart) is a number of
days; `0` or unset removes nothing. With it set, the janitor sweeps after the workspaces, on its own interval (`WORKSPACE_SWEEP_SECS`), and
removes each mirror, a person's or an old shared one, that nothing has used for that long.

* **Idle** is the age of the stamp on `<mirror>.lock`. Every operation on a mirror (fetch, a worktree added or removed, a push) takes that
  lock and stamps it. The sweep does not.
* **In use**, never removed, is a mirror with any of: its lock held (this process or another on the volume; the sweep never waits); an entry
  in its `worktrees/` (a run's workspace, finished or not, still has a worktree on it); a local `agent/*` commit no `origin` ref has (the
  only copy of unpushed work, ADR 0065 decision 7); or anything the sweep cannot read. Each is read again under the mirror's lock.
* A mirror that goes is made again from the remote by the next run that needs it, at the cost of a full clone. The lock file stays.
* The log says how many mirrors went, were in use or were fresh, never which.

Tests: `crates/adam-workspace/tests/mirror_sweep.rs` and `an_idle_mirror_goes_an_active_one_stays_and_off_removes_none` in
`crates/adam-coder/tests/janitor.rs`.
