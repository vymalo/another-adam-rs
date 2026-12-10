# Message parts: rules to check

For people: [Message parts](../../../docs/reference/message-parts.md). This page is what to check when you change how
a message's data parts and files reach the engine and the model. The decision is ADR 0112.

## Invariants

* **A data part is never the person's words.** `data_line` in `crates/adam-a2a-runtime/src/files_in.rs` is the only
  place that writes one, for `default_inbound` and `vymalo_inbound` (also the A2UI part that is not a 1.0 action).
  It builds the line with `SystemLine::Data` (`crates/adam-runtime/src/lines.rs`), so `is_system_line` skips it.
* **The cut is 4 KiB of JSON** (`MAX_DATA_LINE_BYTES`), on a character boundary, then `...`.
* **A file reference is not a data line.** `is_file_ref` routes it to `Files::reference` in `files_in.rs`, before the
  A2UI arm in `vymalo_inbound`. A valid one of a type in `FILE_INPUT_TYPES` goes in the payload's `files`
  (`adam_llm_agent::FILES_KEY`), at most `MAX_INBOUND_FILE_REFS` (10, the same as `adam_llm_agent::MAX_INBOUND_FILES`);
  another type or the eleventh is an `[attached: ...]` line. The id is never written in a line.
* **A malformed reference is refused, never dropped.** `Files::reference` returns `Err`, which the backend maps to
  `BackendError::InvalidParams`. The text names the member, never the value.
* **The agent makes the part.** `crates/adam-llm-agent/src/files.rs` reads `files` into `ContentPart::File` on the start
  message, on a continuing run and on a message delivered to a running one. It is not admitted or kept: no byte.
* **The card says it only when it can be true.** `ServiceConfig::file_refs` (`MODEL_WIRE` is `responses` or unset) makes
  `adam_service::serve` list `ExtensionConfig::file_refs()`; `build_card` in `crates/adam-a2a/src/card.rs` then lists
  `FILE_INPUT_TYPES` in `defaultInputModes`.
* **A `Say` of parts only is valid.** `Say::check` in `crates/adam-engine/src/types.rs`; `message` in
  `crates/adam-engine/src/engine.rs` writes no text part for empty text.
* **A file part is never dropped.** `ContentPart` is closed. `ModelRequest::refuse_files` is the first line of
  `build_request` in `crates/adam-model-openai/src/wire.rs` and `crates/adam-model-anthropic/src/wire.rs`. The
  Responses wire writes it in `file_part`.
* **A file part holds no byte.** `FileRef` has an id, a type and a name; its `Debug` shows the type only.

## Tests

| Claim | Test |
|---|---|
| the line, its type, its edges | `crates/adam-a2a-runtime/src/files_in.rs`: `a_data_part_is_a_marked_line_and_not_the_persons_words`, `json_cannot_end_the_line_or_open_a_fence`, `data_is_cut_at_four_kib_with_dots` |
| a reference goes in the payload, is a line, or is refused | `crates/adam-a2a-runtime/src/files_in.rs`: `a_file_reference_goes_in_the_payload_and_its_size_may_be_a_double`, `a_type_that_is_not_read_and_the_eleventh_file_are_lines_and_never_quote_the_id`, `a_malformed_reference_is_refused_without_quoting_it` |
| the agent makes the part | `crates/adam-llm-agent/src/files.rs` |
| the card | `crates/adam-a2a/src/card.rs`: `the_input_modes_list_the_file_types_only_with_the_extension`; `crates/adam-service/src/config/tests/service.rs`: `the_card_lists_file_refs_with_the_responses_wire` |
| parts only, `Debug` | `crates/adam-engine/src/engine.rs`: `a_say_of_parts_is_a_message_the_inbound_reads`, `a_say_part_debug_holds_no_value`; `crates/adam-engine/tests/parts.rs` |
| the wire | `crates/adam-model-responses/tests/wire.rs`: `a_file_goes_by_id_as_an_input_image_or_an_input_file`, `a_gateway_refusal_of_a_file_is_final` |
| every client sends or refuses | `a_file_is_sent_by_id_or_refused_with_a_class` in `crates/adam-model-testkit/src/lib.rs`, run by each wire's `tests/conformance.rs` |
| the request check | `crates/adam-model/src/types.rs`: `a_request_with_a_file_is_refused_for_a_client_that_cannot_send_one` |

## Unverified

* What the gateway answers for a file it cannot read. The `input_file_*` codes are from the plan's reading of the
  gateway's source, not from a deployed gateway (*unverified* 2026-12-06). Any `4xx` is `Invalid` whatever the code.
* What a file costs a request in tokens. `history::IMAGE_CHARS` stands in for it (*unverified*).
