# adam-workspace: disk budget and cache stamp (slice 6)

Ported through `adam-beneath-root`.

| | Unix | Windows |
|---|---|---|
| Free space (`HostDisk`) | `statvfs` | `GetDiskFreeSpaceExW`: the calling user's free space, quota taken off |
| What a file takes (`DiskBudget`) | allocated blocks (`MetadataExt::blocks`) | the allocation size of the file's own handle; the length when unreadable (it can only overcount) |
| A listing's cache stamp | the metadata directory's time and inode | each slot file's name, length, time and file id (`FileIdInfo`). The directory's own time ticks too slowly to tell two renames apart. A file with no readable id (FAT) means no cache |
