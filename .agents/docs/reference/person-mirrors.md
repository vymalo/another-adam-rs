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

A mirror is a full bare clone, one for each person and repository, made on that person's first run and kept. Nothing removes an idle one yet. That sweep needs the owner's answer on `mirror_idle_ttl`. So does the sweep of the old shared mirrors,
which stay until the operator removes `git/<host>/`. To size `workspace.sharedVolume.size` (or `persistence.size`):

* Add the size of each repository once for each person who works on it. Ten people on two repositories of 1 GiB each is about 20 GiB of mirrors.
* Add the worktrees of the runs in flight (one checkout each) and the scratch the runs make.
* While moving to the mode, add one more copy of each repository: the old shared mirrors stay until the operator removes them.
* Watch the volume's use and grow the claim before it fills: `DiskBudget` refuses a new mirror when the root is full, and the run then fails.

