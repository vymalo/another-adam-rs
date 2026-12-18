# The bench: the three phases of the dry run

Part of [the dry run](dry-run.md). adam makes six model calls for a task, OpenCode three. `lib/dryrun-checks.mjs` decides each phase from the ledger.

1. **Grades and cost.** The environment check passes for each task. Both agents grade 1, 1, 0. A run's cost is its scripted calls times one call's price, and the model saw exactly the calls the ledger settled.
2. **Budget.** A price that makes a call's worst case about $32.8, with a reservation of $34, lets a run make two calls. The third is refused (429) and the run ends `budget_hit`, graded.
3. **Kill and resume.** A child process runs three OpenCode runs and kills itself (`SIGKILL`) after the second call of the second. A new child starts. The first run is not run again, the second has a second attempt with the first's spend kept as waste, the third runs once.
