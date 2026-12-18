# The bench: substitutions, the workspace and the file tools

Part of [the substitutions](the-shared-prompt-substitutions.md). Adam prepares a workspace. For OpenCode the repository is already there.

| Where | adam's words | OpenCode's words |
|---|---|---|
| how-2-workspace | 2. **Prepare the workspace** with `prepare_workspace`. If this conversation already has work of yours on this repository (an earlier task pushed a branch and opened a pull request), carry on with it: pass the same `repo_url` and `base_branch`, and `branch` set to the branch `commit_and_push` reported. You still call `open_pull_request` at the end, and it reports (and updates) the existing pull request instead of opening another. For a separate job, or when no such branch exists, leave `branch` out. A second repository the person named is prepared too, next to the first, and from then on you say `repo` in every call. A repository they did not name is not yours to take: call `request_repository` with a reason, and go on only if they say yes. Each repository you change gets its own `commit_and_push` and pull request. | 2. **Look around.** The repository is already checked out in your working directory, at the base. Work on it there. |
| how-3-read-together | Read the rest with `read_file`: (in a later revision: Read the manifest, the CI file and the other small files together in one `read_files`:) | Read the manifest, the CI file and the other small files with `read`: |
| how-4-file-tools | `read_file`, `write_file`, `edit_file` and `apply_patch` | `read`, `write` and `edit` |
