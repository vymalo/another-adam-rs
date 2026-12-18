# The public check

Part of the [tasks](tasks.md) guide.

**The public check does not walk every upstream task.** `select` needs 80 kept tasks, at most 9 per repository. So `check` walks the tasks in the order `select` uses and stops at 80 kept (`--total N` changes it). That order is `selectionOrder` in `lib/select.mjs`: a seeded shuffle per repository, then rounds taking one task of every repository. `--seed` defaults to the configuration's. A repository with 9 kept is skipped. A short walk prints `shortfall: N of 80 kept`.

**Images.** The image of every checked public task is removed once its verdict and digest are in `check.json`, kept or dropped (`docker image rm`, by digest and tag). So 80 tasks never sit on the disk together (2 to 3.5 GB each). `run` pulls each by its locked digest, just in time ([the runner](the-runner-pilot-and-run.md)).

* Never removed: the workspace image, the pinned coder, and own task images (built here, so not pullable). Also kept: a dropped task's image whose digest a kept task uses.
* A failed removal prints `image not removed`; the verdict stands. `--keep-images` keeps the images of kept tasks.

**Resume.** A re-run continues from `check.json`: a verdict for the task as it is now (same checksum; `infra` is not a verdict) is not run again. **A verdict with no `agentPath` was made under the earlier rule.** The clone path decided, and the empty patch ran only there. So it runs again and `select` does not take it. `--all` walks every task (an audit). `--only ID,ID` runs just those.

Next: [select](tasks-select.md).
