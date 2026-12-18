# The stronger tests (feature `stronger`) (3)

`make` is the function the conformance macro of the same port takes. The model is a few hundred lines of plain Rust written
from the port's contract, **not** from an in-process adapter. A property plays `ADAM_TEST_CASES` random sequences
(`ADAM_TEST_MAX_OPS` operations each) against the adapter and the model, compares every answer, and compares the whole state at
the end; a failing sequence is shrunk and printed with its seed and replay line (`ADAM_TEST_SEED=<seed> ADAM_TEST_CASES=1`).
The properties write with small bounds (three lessons per audience, three problems per scope, three attempts per problem, four
evidence records per scope) so a sequence meets every limit, and with refused texts, retries, revivals, observations, sweeps and
two scopes on one store. A time the adapter chooses is not predicted: the runner checks that it is stable and ordered, and a
sweep cuts at a recording time it has learned.
