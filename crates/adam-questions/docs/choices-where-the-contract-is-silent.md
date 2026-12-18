# Choices where the contract is silent

- The checks run in the order of the contract's table. Where one rule fits two codes, the answer names the first.
- Numbers compare as exact decimals (no floating point), so `0.3` is on a step of `0.1`.
- A day is real in the proleptic Gregorian calendar, years `0000` to `9999`.
- An empty Other, note or required `text` value is refused (`not_offered`, `not_offered`, `missing_required`).
- A top-level `skipped` with `investigate` or `answers` is `not_offered`. An `investigate` names an option whose explore
  is `investigate`, or it is `not_offered`. Its drafts are checked entry by entry, but a missing required entry is not
  an error.
- `explored` is a list of child-session ids. The contract does not give its shape: *unverified*.
- A `step` must be above 0 and a `Number` bound a decimal string (`bad_bounds`).
- `size` of a file reference may arrive as a whole float (`2048.0`), as `file-refs/v1` says a data part carries it.
