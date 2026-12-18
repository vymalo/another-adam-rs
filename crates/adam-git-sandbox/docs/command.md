# adam-git-sandbox: a command

![the lifecycle of a command](lifecycle.svg)

Every ending kills the process group and writes one log line.

## The directory

It must be the root (`GIT_SANDBOX_ROOT`) or below it, in plain components (no `..`). Each component is opened from the root without following a link. A slot or mirror that a run replaced by a link elsewhere is `bad_directory`.

The check runs just before the command starts. Git gets the name, not a descriptor, so a swap in between goes unseen. That is acceptable: the sandbox holds nothing secret.

## The executable

`GIT_SANDBOX_GIT` is the `git` the server runs. It must be an executable file. On Windows that means `*.exe` or `*.com`. `.bat` and `.cmd` are refused, because `cmd.exe` would read the arguments again as its own syntax.
