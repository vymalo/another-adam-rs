# Decisions: run pods and sandboxes

Where a run's commands execute. The text of each ADR is private to the maintainers; see the [index](../09-architecture-decisions.md).

| ADR | Title |
|---|---|
| 0010 | A run works in its repository's devcontainer, on a rootless Podman service |
| 0019 | A run's processes in a pod of their own |
| 0040 | A shared package cache at /cache |
| 0041 | A run pod sees only its own run |
| 0042 | Run pods reach the internet through an egress proxy |
| 0043 | The time a run's commands use in a sandbox is reported as usage |
| 0052 | No Podman: a repository's own environment is a run pod of its image |
| 0071 | A remote sandbox is one more `Environment`, and the seam is the port plus a conformance kit |
| 0085 | An agent keeps the network tier a message names: what each tier means on a run pod and on a laptop |
