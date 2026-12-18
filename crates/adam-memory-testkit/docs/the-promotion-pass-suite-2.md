# The promotion pass suite (2)

`promotion_pass_conformance!(make)` holds a `PromotionPass` (ADR 0096 slice P1) to the cases below. `make` is
`fn(&PassFixture, &Script) -> DynPromotionPass`: it builds the adapter over the fixture's in-process L1, evidence and
memory, judged by the script. `Script` says `Approve`, `Reject` or `Defer` by promotion id, can take the whole judge
down (`set_down`), and records what it was asked (`asked`); `script.reviewer()` is the built-in adapter's judge, and
`fixture.builtin(&script)` is the reference adapter. `PassStores` puts several fixtures (memory scopes) on one store.
