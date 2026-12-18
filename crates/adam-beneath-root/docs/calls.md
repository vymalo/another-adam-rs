# The other calls of `Dir`

Each names one plain component (`check_component`), is relative to the held handle, and follows no reparse point.

| Call | What it does |
|---|---|
| `open_file(name, FileMode::Read)` | opens a file; a reparse point is `ReparsePoint`, a directory `NotFile` |
| `open_file(name, FileMode::CreateNew)` | `FILE_CREATE`: a name that is there, a link too, is `AlreadyExists`, nothing written |
| `create_dir(name)` | `FILE_CREATE` a directory |
| `rename(from, to)` | `FileRenameInfoEx`, `REPLACE_IF_EXISTS` and `POSIX_SEMANTICS`; the renamed path is checked after; an open file at `to` is replaced |
| `remove_file(name)`, `remove_dir(name)` | `FileDispositionInfoEx`, `POSIX_SEMANTICS`; a link goes by `remove_file`, `remove_dir` refuses it |
| `read_dir(max)`, `file_id(file)` | `NtQueryDirectoryFile` entries (links as they are); volume serial and file id |
| `open_root_writable(path)` | a root, and its children, opened for adding |

Three calls take an operator's path and give **no containment** (for the disk budget and the cache stamp):

| Call | What it does |
|---|---|
| `volume_space(path)` | free space of the calling user (quota off) and the volume's size |
| `allocated_size(path)` | `AllocationSize`, so a sparse or compressed file counts what it holds; a final link is measured itself |
| `file_id_at(path)` | the `FileId`, a final link followed (as `stat`) |

Rename and delete with POSIX semantics need NTFS. A failed `NT` call is reported as its Win32 error, so
`NotFound` and `AlreadyExists` are the usual kinds.
