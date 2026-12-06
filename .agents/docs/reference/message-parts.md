# Message parts: rules to check

For people: [Message parts](../../../docs/reference/message-parts.md). This page is what to check when you change how
a message's data parts and files reach the engine. The decision is ADR 0112.

## Invariants

* **A data part is never the person's words.** `data_line` in `crates/adam-a2a-runtime/src/files_in.rs` is the only
  place that writes one, for `default_inbound` and `vymalo_inbound` (also the A2UI part that is not a 1.0 action).
  It builds the line with `SystemLine::Data` (`crates/adam-runtime/src/lines.rs`), so `is_system_line` skips it.
* **The cut is 4 KiB of JSON** (`MAX_DATA_LINE_BYTES`), on a character boundary, then `...`.
* **A file reference is not a data line.** `FILE_REF_TYPE` becomes an `[attached: ...]` line with the safe name and the
  type as a word. The id is never written.
* **A `Say` of parts only is valid.** `Say::check` in `crates/adam-engine/src/types.rs`; `message` in
  `crates/adam-engine/src/engine.rs` writes no text part for empty text.

## Tests

| Claim | Test |
|---|---|
| the line, its type, its edges | `crates/adam-a2a-runtime/src/files_in.rs`: `a_data_part_is_a_marked_line_and_not_the_persons_words`, `json_cannot_end_the_line_or_open_a_fence`, `data_is_cut_at_four_kib_with_dots`, `a_file_reference_is_not_a_data_line_and_its_id_is_not_quoted` |
| parts only, `Debug` | `crates/adam-engine/src/engine.rs`: `a_say_of_parts_is_a_message_the_inbound_reads`, `a_say_part_debug_holds_no_value`; `crates/adam-engine/tests/parts.rs` |
