# Numbers on the wire (2)

`tests/conformance.rs` runs `promotion_pass_conformance!` against a fake delegate. `tests/delegate.rs` holds the gates
(`a_verdict_for_an_unsent_id_applies_nothing`, `a_down_delegate_advances_nothing`, `a_request_holds_no_key_or_id`,
`no_log_line_holds_the_token`), each failure row and the suggestion cases. The fake delegate (`tests/support/mod.rs`) is a
real `adam-a2a` server whose backend plays the judge from a `Script`, with modes for bad answers, a slow or endless
task, a failing task and an undeclared extension. It needs no database. `tests/wire_numbers.rs` reads a request whose numbers are all doubles, and refuses the counts that are not
exactly whole.
