# The bench: the base of a task

Part of [the agents](the-agents.md).

`lib/base.mjs`. Made once for a task image, inside the image with no network. It holds the repository at its base commit, plus one commit that links the ignored top-level entries (`node_modules`, a build directory) to the image's own. Both agents clone that bare repository. Patch collection leaves the links out (`adapterSymlinks`).
