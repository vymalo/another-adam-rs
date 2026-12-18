# What else a held directory does (3)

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
