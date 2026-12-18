# What a command gets

* **The directory** must be the root (`GIT_SANDBOX_ROOT`) or below it, spelled with plain components (no `..`). Every component
  is opened from the root without following a link. A slot or a mirror that a run replaced by a link to somewhere else is refused
  (`bad_directory`). The check runs right before the command starts. Git gets the name and not a descriptor, so a swap in the
  moment between is not seen. What that buys a run is a place in the sandbox, which holds nothing secret. "Opening a directory
  beneath the root" below says how each platform does it.
* **The environment** is the request's, filtered by an allow-list, and a fixed `PATH` (`/usr/local/bin:/usr/bin:/bin`). Allowed:
  the locale and time zone (`LANG`, `LANGUAGE`, `LC_ALL`, `TZ`), `HOME`, the variables that say which repository git works on and who
  wrote the commit (`GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`,
  `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_NAMESPACE`, `GIT_CEILING_DIRECTORIES`, `GIT_DISCOVERY_ACROSS_FILESYSTEM`, `GIT_AUTHOR_*`,
  `GIT_COMMITTER_*`) and the ones that say how it behaves (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM`,
