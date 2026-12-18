# The bench: the pilot and the budget

Part of [the runner, the pilot and the run](the-runner-pilot-and-run.md).

![The budget file: NoBudget, Proposed by bench pilot, Confirmed by bench confirm, Running with bench run, and the way back when the configuration changes.](img/budget-states.svg)

The states are those of `lib/budget.mjs`. A new `bench pilot` deletes the file first, so an old yes never covers a new pilot.

## The pilot is not part of the results

It is the first blocks of the plan, as runs with the prefix `pilot.` and the phase `pilot`, under `perRunBudgetUSD`. `bench run` runs **every block again** under the confirmed budget of each arm. Pilot results are in the report's "Pilot" section and in no rate, pairing or cost per run. The projection includes the re-runs, and the cap counts the pilot's spend.

## The budget

An arm's budget is the larger of:

* 1.5 times the 95th percentile (nearest rank) of its finished pilot runs' cost, plus the largest worst case of one call the pilot saw;
* twice that worst case. A run is refused a call that would not fit, so a smaller budget could make no call.

The proposal shows the p95, the floor and the winner. If a pilot run of an arm ended `budget_hit`, its cost is a ceiling and the p95 is censored. The proposal says so, and `bench confirm --censored` accepts it on purpose.

The projection is checked against the **live** cap at every `bench run`. It shows what is spent and the expected spend by the mean. It shows the plan with a 20 % margin and the worst case (every run uses its whole budget). Above it, `--over-cap` was needed twice. An arm needs three finished pilot runs, so `--blocks` is at least 2. A cap that cannot hold one pilot block is refused at once.
