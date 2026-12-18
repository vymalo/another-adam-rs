# Where it differs from the first spec

1. **There is no private `/tmp`.** Without a mount namespace it cannot be made. The host makes a `0700` directory, sets the
   engine's `TMPDIR` to it and names it; `/tmp` stays denied.
2. **`connect` to a unix path socket.** Landlock (ABI 8) does not govern it and seccomp cannot read the address. So with
   `AF_UNIX` allowed the engine could reach every path socket the user can: the session bus, the keyring, `docker.sock`.
   - `UnixConnect::Never` (the default) closes `connect`; the host passes a descriptor, or the engine `bind`s in the IPC
     directory and `accept`s.
   - `UnixConnect::Anywhere` is for a channel that connects by name (`ipc-channel`, over `SOCK_SEQPACKET`). The probe then
     says the profile alone leaves a hole. **A mount namespace that mounts only the IPC directory closes it**, and the
     host reports the engine isolated only with that layer on.
3. **More is denied than the spec said:** unix datagram and raw sockets, path-based metadata calls, `inotify`, other-process scheduling calls, `fork`/`exec`/`setsid`, SysV and POSIX IPC. A too-broad read path is refused too.
