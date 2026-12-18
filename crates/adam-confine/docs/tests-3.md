# Tests (3)

* `isolation()` says `Full` (all three layers, shown working, **the network off**, a Landlock of ABI 6, which is Linux
  6.12, and a folder that is not the home folder, a system folder or a hidden folder of the home), `Partial(missing)` or
  `None(reason)`. A host offers a mode that never asks only on `Full`. With the network on the sandbox says `Partial`.
* A sandbox that is `None` refuses the command (`ConfineError::Unavailable`); it never runs it bare. A layer that is
  missing is said and not applied (the helper is told), never assumed.
* The network is off unless the host's `NetworkSwitch` is on. The environment is cleared and given back a short list;
  the host's own `PATH`, `HOME`, `TMPDIR` and `LD_*` never reach the command.
* **A login shell runs none of the machine's startup files.** The commands run as `bash -lc`, and a login shell reads
  `/etc/profile` and `/etc/profile.d/*`, which are the desktop's: on Ubuntu 26.04 an input-method script logs through
  `systemd-cat`, which opens the journal's unix socket, which the sandbox refuses, so every command printed "Failed to
  create stream fd: Operation not permitted" before its own output. With a mount namespace `/etc/profile` and
