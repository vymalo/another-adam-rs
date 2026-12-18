# How files and statuses reach the host

Part of [what the host trusts](what-the-host-trusts.md).

| What | How |
|---|---|
| a work tree, a base | `tar -cf -` from a helper container that mounts the work directory read-only; parsed and extracted by `Stack.extractTree` into a directory the harness made |
| OpenCode's stream, stderr and export | `Stack.readFiles`: the three names only, a size cap; a link, FIFO or device in their place is refused, logged and kept out |
| the exit status of OpenCode | the container runtime's (`docker run`'s status and time-out), never a file the agent could write |
| the reward of a grading | read without following a link or blocking (`O_NOFOLLOW`, `O_NONBLOCK`), only a regular file of at most 16 bytes |
| the pushed branches | `git ls-remote` of an `http://` address on the loopback, run in a new empty directory that is not a repository, with discovery stopped and only plain http allowed |
