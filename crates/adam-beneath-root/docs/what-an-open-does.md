# What an open does

On Unix [`adam-git-sandbox`](../../adam-git-sandbox/README.md) does this with `openat` and `O_NOFOLLOW` (its `cwd` module, through
`rustix`, which needs no `unsafe` in the caller). Windows has no `O_NOFOLLOW`. The equal is `NtCreateFile` with a
`RootDirectory` handle and `FILE_OPEN_REPARSE_POINT`. This crate holds the calls that need `unsafe` for it, so
`adam-git-sandbox` and `adam-workspace` stay free of it.

It is a crate of its own, not a module of [`adam-owner-pipe`](../../adam-owner-pipe/README.md) or
[`adam-process-job`](../../adam-process-job/README.md). It is a third subject (paths, not pipes or processes) with other Windows
features and another review. `adam-workspace` takes it for the slot directory (slice 5) and does not link a pipe or a job to do so.

## What an open does

`Dir::open_child(name)`:
