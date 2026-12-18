# adam-beneath-root

Opens, makes, renames and removes names **beneath a directory that is already held**, on Windows, one component at a time.
It refuses every reparse point (a symlink, a junction, a mount point) at each step.

On Unix [`adam-git-sandbox`](../adam-git-sandbox/README.md) does this with `openat` and `O_NOFOLLOW` (its `cwd` module, through
`rustix`, which needs no `unsafe` in the caller). Windows has no `O_NOFOLLOW`. The equal is `NtCreateFile` with a
`RootDirectory` handle and `FILE_OPEN_REPARSE_POINT`. This crate holds the calls that need `unsafe` for it, so
`adam-git-sandbox` and `adam-workspace` stay free of it.

It is a crate of its own, not a module of [`adam-owner-pipe`](../adam-owner-pipe/README.md) or
[`adam-process-job`](../adam-process-job/README.md). It is a third subject (paths, not pipes or processes) with other Windows
features and another review. `adam-workspace` takes it for the slot directory (slice 5) and does not link a pipe or a job to do so.

## What an open does

`Dir::open_child(name)`:

1. `check_component(name)`: one plain name. Refused before any call: empty, `.`, `..`, a separator, a colon (a drive, or a stream
   as in `name:stream`), a control character and a wildcard. Also refused: a trailing dot or space, and a name over 255 UTF-16 units.
   A DOS device name (`NUL`, `CON`, `COM1` ...) is refused too, with or without an extension.
2. `NtCreateFile` relative to the held handle, `FILE_OPEN`, `FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT`. The kernel gets the
   name as it is: no Win32 path parsing, no drive, no `..`.
3. The attributes of the opened handle: a reparse point of any kind is refused (`ReparsePoint`), and so is anything that is not a
   directory (`NotDirectory`).
4. The final path of the handle (`GetFinalPathNameByHandleW`) must be exactly one component below the final path of the held
   directory (`Outside`). A short name (`PROGRA~1`) passes: it is the same entry in the same directory.

`Dir::open_root(path)` follows links in `path`: the operator chose it. Its final path is what children are checked against.

Handles are opened with `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`, so holding one does not stop a run from
replacing the directory.

The check ends when the open does. A command that is later given the path as text opens it again, and a swap between the two is
not seen. The same holds on Unix. What the check buys is that the place was a plain directory of the volume a moment before.

## What else a held directory does

Slice 5 adds what `adam-workspace`'s slot directory needs. Each call names one plain component (`check_component`) and is
relative to the held handle. None follows a reparse point.

| Call | What it does |
|---|---|
| `Dir::open_file(name, FileMode::Read)` | opens a file that is there; a reparse point is `ReparsePoint`, a directory is `NotFile` |
| `Dir::open_file(name, FileMode::CreateNew)` | `FILE_CREATE`: a name that is there, a link included, fails with `AlreadyExists` and nothing is written |
| `Dir::open_entry(name, read)` | opens whatever the name is, a link as itself, for its attributes (`attributes_of`) |
| `Dir::create_dir(name)` | makes a directory (`FILE_CREATE`) |
| `Dir::rename(from, to)` | `FileRenameInfoEx` with `REPLACE_IF_EXISTS` and `POSIX_SEMANTICS`; the target is the directory's current final path and `to` (the system refuses a `RootDirectory`), and the renamed object's path is checked after; an open file at `to` is replaced |
| `Dir::remove_file(name)`, `Dir::remove_dir(name)` | `FileDispositionInfoEx` with `POSIX_SEMANTICS`; a link goes by `remove_file`, and `remove_dir` refuses it |
| `Dir::read_dir(max)` | `NtQueryDirectoryFile` on a handle of its own (an empty name relative to the handle): names, attributes, sizes and times, links as they are |
| `file_id(file)` | the volume serial number and file id (`FileIdInfo`): what the Unix device and inode are |
| `Dir::open_root_writable(path)` | a root that is also opened for adding files and directories; its children are too |

Slice 6 adds three calls that take a path, for `adam-workspace`'s disk budget and its cache stamp. They name no child of a held
directory. The path is the operator's, so they give no containment.

| Call | What it does |
|---|---|
| `volume_space(path)` | `GetDiskFreeSpaceExW`: the free space of the calling user (quota taken off) and the size of the volume `path` is on |
| `allocated_size(path)` | `AllocationSize` of the object (`FileStandardInfo`), so a sparse or compressed file counts what it holds; a link at the end is measured itself |
| `file_id_at(path)` | the `FileId` of the object at `path`, a link at the end followed (as `stat` does) |

A rename and a delete with POSIX semantics need an NTFS volume. Every handle is opened with `FILE_SHARE_DELETE`, so an open
file does not stop either. A failed `NT` call is told as the Win32 error it maps to (`RtlNtStatusToDosError`), so `NotFound`
and `AlreadyExists` are the kinds they are elsewhere.

## What is checked where

| Check | Runs on |
|---|---|
| `check_component`: the names above | every target (unit tests in `src/component.rs`) |
| The crate type-checks for Windows | CI, `cargo xtask check windows-check` (also through `adam-git-sandbox` and `adam-workspace`) |
| A plain subdirectory opens; a junction or a symlink is refused at the end and on the way; a directory swapped for a junction is refused; `..`, a drive, a stream and a device name are refused; a file and a missing name are not directories | a Windows runner only (tests in `src/windows.rs`, CI job `windows-test`) |
| A file is made and read back; create-new refuses a name that is there and a link in the way; a file name that leaves the directory is refused; a rename replaces an open file; a link is renamed and removed itself; a directory is made, listed and removed; two names of a file have one id; a volume's space is read; a file's allocation is at least what was written and a junction is measured itself; a path and its handle have one id | the same job. *Unverified* until it has run |

Facts about Windows here come from the Microsoft documentation of `NtCreateFile`, `FILE_OPEN_REPARSE_POINT`,
`GetFinalPathNameByHandleW` and the naming of files. They are *verified* by reading on 2026-12-13, not by a run.

## Tests

```sh
cargo test -p adam-beneath-root --locked
cargo check -p adam-beneath-root --target x86_64-pc-windows-gnu --tests --locked
```
