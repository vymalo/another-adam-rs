# Testing: the stronger tests

Part of [testing](../testing.md).

The property and race suites of every store (ADR 0095) sit behind the cargo feature `stronger`, so a pull request
does not build them. Run them before you push a change to a store, the testkit or the commit and lease paths:

```sh
docker compose up -d --wait        # with the three database variables set
cargo xtask ci stronger            # --quick (default): 256 sequences, 20 race rounds
cargo xtask ci stronger --full     # what main runs: 4096 sequences, 200 rounds
cargo xtask ci stronger --deep     # nightly: 8192 sequences, 600 rounds, 32 fault scripts
cargo xtask ci stronger --only postgres    # or redis
```

It needs `cargo-nextest` and, per adapter, its database variable (a missing one fails). It prints the seed first and
the line that replays the run. `ADAM_TEST_SEED`, `ADAM_TEST_CASES`, `ADAM_TEST_MAX_OPS`, `ADAM_TEST_RACE_ROUNDS` and
`ADAM_TEST_RACE_WORKERS` override the mode.

CI runs `stronger.yml` on every push to `main` and to `fix/tests/<name>` (not pull requests, not docs-only pushes), or
by hand. A red `main` opens one issue with the run, the seed and the commits since the last green run; a green run
closes it. Fix it on a `fix/tests/<name>` branch: each push runs the whole suite. A case is never skipped, retried or
quarantined.

* [Which suite owns which invariant](which-suite-owns-which-invariant.md)
* [The memory ports](the-memory-ports.md)
* [The performance budgets](the-performance-budgets.md)
* [Faults on the wire and kills](faults-on-the-wire-and-kills.md)
