# What the host trusts

Part of the [bench guide](../README.md).

An agent's files are written by the agent. The harness's host is the owner's machine, with the model's key in its environment. So one principle holds everywhere:

> **The host never runs git in, reads a file from, or deletes a file in a place a container could write.**

What a container wrote reaches the host as a tar stream parsed with limits (`lib/tarstream.mjs`). It holds regular files and directories only. A symbolic link is allowed only in a work tree and is never followed. No hard link, device or FIFO. Every name is normalised and refused if absolute or holding `..`. Bytes, entries and one file are capped.

**A bad entry** is refused and skipped. That is a FIFO, a device, an unasked link or a file over its cap. Its path and reason go to the run record and the report, and the run goes on. Only a broken stream (a wrong checksum, a name that leaves the target) or one over the total cap is infrastructure. What the host writes, it owns. What a container left is removed by a container (as the owning user) and checked to be gone.

* [How files and statuses reach the host](host-trust-reads.md)
* [The base of a task](host-trust-the-base.md)
* [Environments and tokens](host-trust-environments.md)
