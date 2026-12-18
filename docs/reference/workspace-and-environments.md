# Workspace, placement and environments

Where a run's files live and where its processes run: the coder's side of the platform. Overview:
[Architecture](../architecture/07-deployment-view.md#where-a-runs-files-and-processes-live). Code: `crates/adam-workspace`
(workspaces, `Environment`, credentials), `crates/adam-code-host-github` (`CodeHost`, App credentials),
`crates/adam-env-kubernetes`, `crates/adam-host` (`Placement`), `crates/adam-coder`.

- [Placement: which worker holds a run's files](workspace-and-environments/placement.md)
- [Run owner and adoption](workspace-and-environments/owner.md)

Other sections (a run's workspace, environments) are in
[the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md).
