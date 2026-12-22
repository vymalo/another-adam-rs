# adam-workspace: a slot's directory per platform

`safe_fs::SlotDir` opens a slot's directory once and holds it. Everything the coder does in the slot is relative to
that held directory, so a run cannot lead it elsewhere by renaming or replacing a name. Each platform has its own
implementation (`safe_fs/slot_dir/unix.rs`, `windows.rs`, ADR 0114 slice 5). The walk, link resolution and `SlotDir`
itself are shared.

| | Unix | Windows |
|---|---|---|
| Held as | a descriptor | a handle, through [`adam-beneath-root`](../../adam-beneath-root/README.md) (it holds the `unsafe`) |
| A name is opened with | `openat2` with `RESOLVE_BENEATH`, or `openat` and `O_NOFOLLOW` | `NtCreateFile` relative to the handle, not following a reparse point |
| Refused | a symlink at any component | a symlink, junction or mount point at any component; `..`, a drive, a stream, a device name |
| A file is made with | `O_EXCL` | `FILE_CREATE`. A name that is there, a link included, is `AlreadyExists` |
| A file is replaced by | a new file and `renameat` | a new file and `FileRenameInfoEx` with POSIX semantics (NTFS) |
| A link staying inside the slot | followed on a read | refused: `read_link` and `symlink` are `Unsupported` |
| `set_private`, `make_private` | mode `0700` | an ACL for the user alone |
| `is_still_here` compares | device and inode | the volume's file id |

## Links on Windows

Windows refuses every symbolic link, junction and mount point, also one that points inside the workspace.

* **What is refused:** reading, writing, or passing through a link with adam's own file operations. `copy_into`
  does not copy one ([platform differences](platform.md)).
* **Why:** a link must not lead those operations out of the workspace. Checking where it points first can be raced:
  a command can change the link between the check and the use.
* **What it costs:** a repository that contains symbolic links is partly unusable on Windows. Name the target
  itself instead of the link.
* **What it does not cover:** commands the agent runs, and `git`, follow links as the system does.

Where Git cannot make links, it writes each one as a small text file. The file holds the link's text
([`core.symlinks`](https://git-scm.com/docs/git-config), *verified* 2026-12-22 in Git's documentation source).
Such a file is not a link: adam reads it as that text.
