# Fetch the public tasks

Part of the [tasks](tasks.md) guide.

**Fetch.** `bench tasks fetch` clones the upstream repository, checks out the pinned commit, checks every file against `v2/SHA256SUMS` and lists the tasks. The check covers the whole tree. Every file of a task is listed, there is no symlink anywhere, and every listed path is in normal form (`a//b` and `a/../b` are refused). A reused clone is cleaned (`git clean -ffdx`) and its origin must be the configured URL. A task's checksum in the lock is the hash of its `SHA256SUMS` lines.

Next: [mine and lint](tasks-mine-and-lint.md).
