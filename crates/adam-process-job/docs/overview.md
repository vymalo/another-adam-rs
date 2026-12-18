# Overview

On Unix [`adam-git-sandbox`](../../adam-git-sandbox/README.md) runs git in a process group of its own. It sends `SIGKILL` to the
group, so a filter that daemonised does not stay. Windows has no such group to kill. A Job Object is the equal: the kernel
keeps the set of processes and ends them all. This crate holds the one place that needs `unsafe` for it, so `adam-git-sandbox`
stays `forbid(unsafe_code)`.

It is a crate of its own, not a module of [`adam-owner-pipe`](../../adam-owner-pipe/README.md). It is another subject (processes,
not pipes) with other Windows features and another review. A reader of one needs none of the other.
