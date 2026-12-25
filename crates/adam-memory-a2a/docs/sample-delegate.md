# adam-memory-a2a: the sample delegate and tests

Two examples in `dev/promotion-delegate/` make the extension runnable:

- `promotion-delegate` is a small `adam-a2a` server whose card declares `promotion/v1`. It judges by a fixed rule with no model: approve, unless the remedy holds `rm -rf`, `--force`, `--no-verify` or `| sh`. `DELEGATE_LISTEN` (default `127.0.0.1:8095`) and `DELEGATE_TOKEN` (default the dummy `dev-token`) configure it.
- `promotion-pass` runs one `A2aPass` over in-process stores with two candidates against `DELEGATE_URL`, and prints one `key=value` line per fact.

`cargo xtask dev e2e promotion` builds both and asserts the outcome. It expects a card with the extension, one lesson with the delegate's text, one rejection and an advanced watermark. A wrong token must fail and write nothing. It is not in CI.

## Tests

- `tests/conformance.rs`: `promotion_pass_conformance!` against a fake delegate.
- `tests/delegate.rs`: the gates, each failure row and the suggestion cases.
- `tests/wire_numbers.rs`: all-double numbers read, non-whole counts refused.
- `tests/stronger_*.rs`: the suites against the in-process references.

The fake (`tests/support/mod.rs`) is a real `adam-a2a` server whose backend plays the judge from a `Script`. Its modes cover bad answers, slow or endless tasks, failing tasks and an undeclared extension. It needs no database.
