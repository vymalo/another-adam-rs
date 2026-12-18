# What else a held directory does (2)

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
