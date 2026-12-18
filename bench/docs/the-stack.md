# The bench: the stack

Part of the [bench guide](../README.md). `bench/compose.yaml` reuses the dev stack's pieces without changing `dev/`. `lib/stack.mjs` drives it with `docker compose`. It starts the arms and the grading as **host containers** of the task image on the host's Docker. Each image is in the host's store once. Every container of ours runs **the coder image of `bench/pins.json`**. The only other images are the dev stack's postgres, WireMock and git server.

All networks are internal except `egress`. A test over the rendered file holds each member list.

![The four networks: slot-N, gitpub-net, verifier and egress, with their members.](img/stack-networks.svg)

* [Services and host containers](stack-services.md)
* [Isolation and the meter](stack-isolation-and-meter.md)
* [Before each run, uid and limits, and the build](stack-before-each-run.md)

The compose file has two slots. A third needs its own services (listed in the file's header) and a database.
