# Select

Part of the [tasks](tasks.md) guide.

**Select.** `bench tasks select` keeps checked tasks without a `.devcontainer` whose check still fits. A result carries the task's checksum and image digest, and is ignored when either changed.

* public: 80, at most 9 per repository. It takes the first such tasks in the selection order, so a stopped walk's partial `check.json` selects the same set a full check would.
* own: 20, at most 6 per repository, at most 6 from `selfRepo`. Stratified by repository with the seeded generator of `lib/stats.mjs`.

It writes the lock files. The same seed gives the same list.
