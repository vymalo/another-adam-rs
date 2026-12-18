# The file and the checks

**The file `J`.** One line per entry, each exactly `{"custom_id":C,"method":"POST","url":E,"body":B}` and `\n`. `C` and `E`
are JSON strings, and `E` is `M.endpoint`. **`B` is the line's body bytes**: the bytes between the first `,"body":` and the
line's final `}`. `B` is compact JSON with no raw newline, so the file splits on `\n`.

**The gateway checks in this order. One failure refuses the whole upload: no part is forwarded, nothing is stored.**

1. The request's pair passes the checks of a direct call, and `U` is in `M.lines[*].run`. The checks: present once each, the binding hashes to the envelope's payload, the envelope is fresh and verifies.
2. `M` parses with `version` 1, and `SHA-256(J)` is `jsonl_sha256`.
3. `J` ends with `\n`, has `len(M.lines)` lines. Line `i` has the shape above for `M.lines[i]`. It has `custom_id` equal, `method` `POST`, `url` `M.endpoint`, exactly those four members, `B` valid JSON equal to the line's `body`. `custom_id`s are
   distinct. (`verify_upload` does 2 and 3.)
4. **`SHA-256(B)` equals `M.lines[i].body_sha256`.**
5. For every `i`, `proof.prompt_user_signature` and `proof.prompt_binding` pass the header checks of a direct call of run
   `M.lines[i].run`; the run's person is the envelope's. **A failing pair refuses the upload.** An envelope is reusable by
   design, so there is no nonce; its age is checked as for a direct call.

On success the gateway stores, under the file id the provider answers: the SHA-256 of `M`, the set of `(custom_id, run)`, and
each run's person. It forwards `J` with `purpose=batch`.
