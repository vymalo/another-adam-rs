# The bench: collecting a tree and the quality review

Part of [agent variants](agent-variants.md).

**Collecting a tree.** The working tree is read without the dependency and cache folders (`HEAVY_DIRS`, `lib/agents/common.mjs`: `node_modules`, `.mypy_cache`, `__pycache__`, ...) that the base tracks no file under. The patch leaves tool caches out (`TOOL_CACHES`, `lib/grade.mjs`). element-web's `node_modules` was over the tree's size limit, and a `.mypy_cache` over the patch's. A folder the base tracks is read, or its files would look deleted.

**Quality review.** `bench review` scores every Done run's patch with the configured model at `max`. One rubric serves every cell (`lib/review.mjs`: correctness, tests, design, scope, hygiene, docs, overall, 1 to 5). The review is blind to agent, arm and run id, in a seeded order that mixes the cells. Files under tool caches are cut out first and counted as stray files. Results go to `$BENCH_HOME/reviews.jsonl`. A run reviewed with the same patch and rubric is not sent again. The spend counts against the cap with the ledger's. The report's "Quality (blind review)" section shows the means per cell.
