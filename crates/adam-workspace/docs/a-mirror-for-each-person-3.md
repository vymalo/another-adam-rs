# A mirror for each person (3)

| | Unix | Windows |
|---|---|---|
| The free space (`HostDisk`) | `statvfs` | `GetDiskFreeSpaceExW`: the free space of the calling user, quota taken off |
| What a file takes (`DiskBudget`) | allocated blocks (`MetadataExt::blocks`) | the allocation size of the file's own handle; the length when that cannot be read (it can only overcount) |
| A listing's cache stamp | the metadata directory's time and inode | each slot file's name, length, time and file id (`FileIdInfo`); the directory's own time ticks too slowly to tell two renames apart. A file with no readable id (FAT) means no cache |

Slice 7 ports the rest. The crate compiles on Windows and its tests run there (CI job `windows-test`,
`xtask ci windows-test`). `xtask check windows-check` fails on a Unix-only API in any file:
