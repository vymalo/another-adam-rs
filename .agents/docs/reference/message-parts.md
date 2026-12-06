# Message parts: rules to check

For people: [Message parts](../../../docs/reference/message-parts.md). This page is what to check when you change how
a message's data parts and files reach the engine and the model. The decision is ADR 0112.

## Invariants

* **A data part is never the person's words.** `data_line` in `crates/adam-a2a-runtime/src/files_in.rs` is the only
  place that writes one, for `default_inbound` and `vymalo_inbound` (also the A2UI part that is not a 1.0 action).
  It builds the line with `SystemLine::Data` (`crates/adam-runtime/src/lines.rs`), so `is_system_line` skips it.
* **The cut is 4 KiB of JSON** (`MAX_DATA_LINE_BYTES`), on a character boundary, then `...`.
* **A file reference is not a data line.** `FILE_REF_TYPE` becomes an `[attached: ...]` line with the safe name and the
  type as a word. The id is never written.
* **A `Say` of parts only is valid.** `Say::check` in `crates/adam-engine/src/types.rs`; `message` in
  `crates/adam-engine/src/engine.rs` writes no text part for empty text.
* **A file part is never dropped.** `ContentPart` is closed. `ModelRequest::refuse_files` is the first line of
  `build_request` in `crates/adam-model-openai/src/wire.rs` and `crates/adam-model-anthropic/src/wire.rs`. The
  Responses wire writes it in `file_part`.
* **A file part holds no byte.** `FileRef` has an id, a type and a name; its `Debug` shows the type only.

## Tests

| Claim | Test |
|---|---|
| the line, its type, its edges | `crates/adam-a2a-runtime/src/files_in.rs`: `a_data_part_is_a_marked_line_and_not_the_persons_words`, `json_cannot_end_the_line_or_open_a_fence`, `data_is_cut_at_four_kib_with_dots`, `a_file_reference_is_not_a_data_line_and_its_id_is_not_quoted` |
| parts only, `Debug` | `crates/adam-engine/src/engine.rs`: `a_say_of_parts_is_a_message_the_inbound_reads`, `a_say_part_debug_holds_no_value`; `crates/adam-engine/tests/parts.rs` |
| the wire | `crates/adam-model-responses/tests/wire.rs`: `a_file_goes_by_id_as_an_input_image_or_an_input_file`, `a_gateway_refusal_of_a_file_is_final` |
| every client sends or refuses | `a_file_is_sent_by_id_or_refused_with_a_class` in `crates/adam-model-testkit/src/lib.rs`, run by each wire's `tests/conformance.rs` |
| the request check | `crates/adam-model/src/types.rs`: `a_request_with_a_file_is_refused_for_a_client_that_cannot_send_one` |

## Unverified

* What the gateway answers for a file it cannot read. The `input_file_*` codes are from the plan's reading of the
  gateway's source, not from a deployed gateway (*unverified* 2026-12-06). Any `4xx` is `Invalid` whatever the code.
* What a file costs a request in tokens. `history::IMAGE_CHARS` stands in for it (*unverified*).
