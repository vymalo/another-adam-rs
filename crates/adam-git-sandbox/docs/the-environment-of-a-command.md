# The environment of a command

The server gives a command only the names of an allow-list, and its own `PATH` (`FIXED_PATH`). On Unix a name is exact. On
Windows a name is not case-sensitive: `Home` is `HOME`. It is kept once, in the spelling of the list. A name with a letter
outside ASCII is never allowed. `FIXED_PATH` on Windows is the `usr\bin` of a Git for Windows in its default place and the
system directories.

## Opening a directory beneath the root

The `cwd` module holds the volume's directory open and opens each component of a requested directory from it. One implementation per
platform:

| Target | Holds the directory as | Opens a component with | Refuses |
|---|---|---|---|
| Unix | a descriptor | `openat` with `O_NOFOLLOW` | a symlink |
| Windows | a handle, by [`adam-beneath-root`](../../adam-beneath-root/README.md) | `NtCreateFile` relative to the handle, without following | every reparse point: a symlink, a junction, a mount point |
