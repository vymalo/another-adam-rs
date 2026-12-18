# Limits the host knows about

Low risk, host contract.

- **A read grant is judged at its root.** The owner and mode rule is checked on the grant, not on every entry below it.
  "Read-only filesystem" means a read-only *mount*. The same files can be writable through another mount, and a writable mount can sit inside a read-only grant (Landlock covers the whole hierarchy). So another process that can write below a
  grant can feed the engine what it reads. A host that builds its own mounts keeps them read-only throughout; a host with a
  squashfs only (an AppImage) is covered.
- **What `close_range` cannot take back.** A shared writable mapping of an outside file made before entering stays
  writable. Descriptors 0, 1 and 2 keep their power (stderr redirected to a file can be written). "Open nothing before"
  includes mappings; standard error should be a descriptor the engine may write.

**Outside the profile**, the host's mount, pid and network namespaces contain these:

- an abstract socket name can be bound (squatted) in the host's network namespace;
- `/proc/self/net/*` lists the host's sockets;
- `stat` of a path outside the grants says whether it exists;
- a descriptor the host leaves open keeps its power.
