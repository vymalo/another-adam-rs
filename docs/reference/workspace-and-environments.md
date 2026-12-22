# Workspace, placement and environments

Where a run's files live and where its processes run: the coder's side of the platform. Overview:
[Architecture](../architecture/deployment/01-workspace-and-placement.md). Code: `crates/adam-workspace`
(workspaces, `Environment`, credentials), `crates/adam-code-host-github` (`CodeHost`, App credentials),
`crates/adam-env-kubernetes`, `crates/adam-host` (`Placement`), `crates/adam-coder`.

- [Placement: which worker holds a run's files](workspace-and-environments/placement.md)
- [Run owner and adoption](workspace-and-environments/owner.md)

## Links on Windows

The file tools refuse every symbolic link, junction and mount point, also one that points inside the workspace.
A link must not lead them out, and checking its target first can be raced.
So a repository that contains symbolic links is partly unusable on Windows. Commands and `git` are not covered.
[Details](../../crates/adam-workspace/docs/slot-dir.md#links-on-windows).

Other sections (a run's workspace, environments) are in
