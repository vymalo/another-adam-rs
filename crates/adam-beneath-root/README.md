# adam-beneath-root

Opens, makes, renames and removes names **beneath a held directory** on Windows, one component at a time,
refusing every reparse point (symlink, junction, mount point) at each step.

On Unix [`adam-git-sandbox`](../adam-git-sandbox/README.md) does this with `openat` and `O_NOFOLLOW`. Windows
has none; the equal is `NtCreateFile` with a `RootDirectory` handle and `FILE_OPEN_REPARSE_POINT`. This crate
holds those `unsafe` calls so `adam-git-sandbox` and `adam-workspace` stay free of it. It is a crate of its own,
not a module of [`adam-owner-pipe`](../adam-owner-pipe/README.md) or
[`adam-process-job`](../adam-process-job/README.md): paths are a third subject with their own review.
`adam-workspace` takes it for the slot directory.

[What an open does](docs/open-child.md): one plain name, `NtCreateFile` relative to the handle, reparse points
refused, final path checked. [The other calls](docs/calls.md). Windows facts come from Microsoft's documentation
(read 2026-12-13), not from a run.

## Tests

```sh
cargo test -p adam-beneath-root --locked
cargo check -p adam-beneath-root --target x86_64-pc-windows-gnu --tests --locked
```

`check_component` is tested everywhere. The Windows behaviour (junction or symlink refused, swapped directory
refused, the calls) runs only in the CI job `windows-test`, unverified until it has run.
