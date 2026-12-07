# The bench: grading and what the host trusts

Part of the [bench guide](../README.md).

## Grading

**A principle.** Grading runs the agent's code: its patched sources run inside the test process. So no grader can be
made tamper-proof against code that runs inside it. The harness makes tampering hard and visible. It takes nothing
from the agent's tree but its files, strips what may not change, demands that every signal agree, and lists every
patch that touches the grading's own machinery as **suspect**, for a person to read. The report says so.

`bench/lib/grade.mjs`:

* **Collecting.** The agent's `.git` is never read or run (its `config`, filters, hooks and attributes can execute
  commands). `collectPatch` clones the base from a repository the harness owns, copies the files of the agent's tree
  over it (symlinks are copied as links and never followed, nested repositories are not entered), then runs
  `git add -A` and `git diff --cached --binary <base>` with no system or global configuration, no hooks, no attributes
  file, no fsmonitor and no textconv. Untracked files and binaries are included; the symlinks the adapter committed to
  `/app/...` are left out; more than 5 MB stops with an error. The patch follows the **base's** `.gitignore`: the
  agent's change to a `.gitignore` is dropped, and so are changes inside ignored paths or nested repositories.
* **Stripping.** Before the patch is applied, every change to the hidden test files, to any path the miner calls a test
  path (`tests/`, `*_test.*`, `tests.rs`, `testing/`, ...), to `conftest.py`, `pytest.ini`, `tox.ini`, `noxfile.py`,
  jest, vitest, mocha and karma configuration and to `.gitattributes` is removed, and the removed paths are recorded with
  the run. Changes to `pyproject.toml`, `setup.cfg`, `Cargo.toml`, `package.json` and `go.mod` that configure tests (a
  `[tool.pytest*]` table, `[[test]]`, `harness`, a `test` script) are kept and flagged **suspect**.
* **Grading.** The stripped patch is applied in a **new container of the task image, by digest**, `/tests` is mounted
  **read-only in that container only**, `bash /tests/test.sh` runs, and the reward is read from a directory made empty
  for that attempt, after the container has ended. The tests and the patch are mounted from the harness's own
  directories; the logs directory is a new one for each attempt, and the reward is opened without following a link
  and without blocking. A pass needs **all** of: exit status 0, a reward of exactly `1` written
  during the attempt, and no error. A reward of `1` with another exit status is a fail and **suspect**. A patch whose added
  lines mention `reward.txt`, `/logs/verifier`, `/tests/` or `test.sh` is graded as it is and **suspect** too. The agent's
  container is on the slot's network (the meter, the git server, postgres and the mock), which is internal; the grading
  container has the verifier's network.
* **The verifier's network is an allow-list:** `none`, `default` (the internal `verifier` network, shared by the
  gradings), `public` (the `egress` network, alone in its window), or a name in `tasks.verifierNetworks` of the
  local configuration. `host` and anything else is refused, when the task is read and again when the container starts.
  `public` is what upstream's `network_mode = "public"` is: a route to the internet, as the agent's `no-network` is none.
* **A `public` verifier is probed first.** Before the patch is applied, the grading container itself opens a TCP
  connection to each of `registry.npmjs.org`, `pypi.org` and `proxy.golang.org` on 443 (`EGRESS_PROBE`, bash's
  `/dev/tcp`, 20 s each). One that fails ends the attempt with exit 98, an infrastructure error: a network with no route
  out makes the grade `invalid` and a check's verdict `infra` (not recorded), never a fail or `gold-fails`. No proxy is
  given to a verifier, so a host whose containers reach the internet only through a proxy cannot grade `public` tasks.
* **Three attempts, two of three pass; a split is `flaky`.** An attempt that ends in an infrastructure error (exit 125,
  126, 127, 98, or a timeout of the container) is tried again, at most twice; if it is still one the grade is **`invalid`**:
  left out of the rates and listed in the report, never a fail. A patch that does not apply is a fail.
* **Suspect list.** The report has a section with every suspect run: the reasons, what was stripped and the path of the
  patch, for a person to read. A suspect run is graded as it is and counted as it is.

The runtime is the `Containers` interface of `lib/containers.mjs`: `HostContainers` runs
`docker run --rm --pull=never ...` on the host (the arguments are the pure function `buildRunArgs`), and `FakeContainers`
is for tests. A mount source is a path on the host: the work directory of a slot is `$BENCH_HOME/work/<slot>`, mounted
at `/work`.

## What the host trusts

An agent's files are written by the agent. The harness's host is the owner's machine, with the model's key in its
environment. So one principle holds everywhere:

> **The host never runs git in, reads a file from, or deletes a file in a place a container could write.** What a
> container wrote reaches the host as a tar stream the harness parses with limits (`lib/tarstream.mjs`): regular files and
> directories only (a symbolic link only in a work tree, and it is never followed), no hard link, device or FIFO, every
> name normalised and refused if it is absolute or holds `..`, a cap on the bytes, the entries and one file. **A bad entry
> (a FIFO, a device, a link nobody asked for, a file over its cap) is refused and skipped**: its path and reason go to the run
> record and the report, and the run goes on; only a broken stream (a wrong checksum, a name that leaves the target) or one over
> the total cap is infrastructure. What the
> host itself writes, it owns. What a container left is removed by a container (as the owning user) and checked to be gone.

| What | How |
|---|---|
| a work tree, a base | `tar -cf -` from a helper container that mounts the work directory read-only, parsed and extracted by `Stack.extractTree` into a directory the harness made |
| OpenCode's stream, stderr and export | `Stack.readFiles`: the three names only, a size cap, and a link, FIFO or device in their place is refused, logged and kept out |
| the exit status of OpenCode | the container runtime's (`docker run`'s status and its time-out), never a file the agent could write |
| the reward of a grading | read without following a link or blocking (`O_NOFOLLOW`, `O_NONBLOCK`), only if it is a regular file of at most 16 bytes |
| the base of a task | made in the slot's work directory by the task image for each run, because `/work/bench-base` is shared by every task; the host builds its own repository from a tar of the tree once per (task, image, workdir) and reuses it (under `$BENCH_HOME`); adam's copy is pushed to the git server by a one-shot container with no secret. The marker's tree is computed from `tree` itself in a repository of its own, with the host's git options, because the clone's `HEAD^{tree}` tracks a submodule that `tree` holds as an empty directory (openlibrary, teleport). The base is written by the task image's user (often root) and read as uid 10001: the readers name `safe.directory` in a global file (`SAFE_DIRECTORY_LINES`), since the git of a task image ignores `-c` and `GIT_CONFIG_COUNT` for a local clone and answers "Could not read from remote repository" |
| the pushed branches | `git ls-remote` of an `http://` address on the loopback, run in a new empty directory that is not a repository, with discovery stopped and only plain http allowed |
| the environment of a host git | an allow-list (`PATH`, locale, temp directory); the model's key, a proxy and any credential are not in it. The clone and the fetch of the upstream tasks run in it too (`lib/upstream.mjs`), so an upstream cannot see the key |
| the environment of a `docker` child | the same allow-list everywhere (`lib/containers.mjs` `dockerEnv`): `PATH`, `HOME`, `DOCKER_HOST`, `DOCKER_CONTEXT`, `DOCKER_CONFIG`, `DOCKER_TLS_VERIFY`, `DOCKER_CERT_PATH`, `XDG_RUNTIME_DIR`, `TMPDIR`, `SSL_CERT_FILE`, `SSL_CERT_DIR`. Every entry is a path or a flag, never a secret; a proxy variable is not in it, because it can carry a password. The stack's compose calls and host containers, `bench tasks` and every probe of `bench doctor` use it, so the model's key and the rest of the harness's environment cannot reach a container with `-e`, a crash dump or `ps e` |
| the environment of the host's `ip` | the same allow-list as a `docker` child (`Stack.meterHostAddress`), because a compose call starts it to find the meter's address |
| a token | never on a command line: the coder's settings are in a 0600 file removed once the coder exists, OpenCode's configuration goes in on stdin |
