# A mirror for each person (2)

| | Unix | Windows |
|---|---|---|
| A directory is held as | a descriptor | a handle, through [`adam-beneath-root`](../../adam-beneath-root/README.md) (it holds the `unsafe`) |
| A name is opened with | `openat2` with `RESOLVE_BENEATH`, or `openat` and `O_NOFOLLOW` | `NtCreateFile` relative to the handle, without following a reparse point |
| Refused | a symlink at any component | a symlink, a junction or a mount point at any component; `..`, a drive, a stream and a device name |
| A file is made with | `O_EXCL` | `FILE_CREATE`; a name that is there, a link included, is `AlreadyExists` |
| A file is replaced by | a new file and `renameat` | a new file and `FileRenameInfoEx` with POSIX semantics (NTFS) |
| A link that stays inside the slot | followed on a read | refused: `read_link` and `symlink` are `Unsupported` |
| `set_private` and `make_private` | mode `0700` | an ACL for the user alone |
| `SlotDir::is_still_here` compares | the device and the inode | the volume's file id |

Slice 6 ports the disk budget and the metadata stamp, through `adam-beneath-root`:
