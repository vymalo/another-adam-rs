# Roadmap: incomplete, many people and scale

Part of the [roadmap](../../ROADMAP.md).

| What | State | What would prove it |
|---|---|---|
| A run pod holds no model key (ADR 0038; #119) | built: no Secret in a run pod, and the policy refuses any (#401) | done: render check and kind |
| The coder checks who the person is (ADR 0072, accepted 2026-12-12; #121) | slices 1 and 2 built: the assertion is verified (`PERSON_*`), and with a lease key the coder asks GitHub as the person before a clone or push (#983). Since `v0.43.2` it accepts a lease that holds a renewal handle (#1074); before, it refused every lease of an orchestrator with renewal on. Off by default | a person is refused a repository they cannot reach, on a real cluster |
| A git mirror per person (#122) | built (#960, #961); the idle-mirror sweep is off by default (`MIRROR_IDLE_TTL`) | a run pod cannot read another person's refs ([`kind-person-mirrors.sh`](../../deploy/coder/tests/kind-person-mirrors.sh)) |
| The package cache (#123) | settled: no shared writable cache; only a named claim is admitted (ADR 0040) | a run cannot read what another's build wrote ([`kind-cache-isolation.sh`](../../deploy/coder/tests/kind-cache-isolation.sh)) |
| The coder's database for scale (#127) | pruning built (`RUN_RETENTION_DAYS`, 90); pooler CI passes. Backups are [built, unproven](../how-to/back-up-the-coder-database.md) | backups, a pooler check, chart values for several instances |
| The activity route for scaling (ADR 0083) | listener, tokens and revision route (#962) built; every store answers `openRuns` (ANR-1575); no scaler used them on a cluster | the platform's operator reads it on a cluster |
