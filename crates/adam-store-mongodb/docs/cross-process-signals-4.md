# Cross-process signals (4)

  with blobs costs two reads and one write more. `migrate()` marks every blob a version 5
  database holds, once, so the first sweep after the upgrade examines them all. A version 5 binary
  running beside a version 6 one does not mark the blobs it stores: the new sweep never reads them,
  so they stay (a leak, never a loss) until a version 5 sweep collects them; upgrade every writer.
* `create_run` and `commit_run` return the record with `state` set to `null`: the caller supplied the
  state, and returning it would convert the document back on every transition. `load_run`,
  `load_head`, the claim, `open_run_for_conversation` and the listings answer the **contract
  document**: the current head when `head_version == version`, the stored `state` otherwise (ADR 0055,
  the contract release). `journal_put` returns the stored payload (the loop decodes the step's
  outcome from it).
* `run_header` is one `find_one` projected to the header and `lease_until`: the state is never read,
  so a reader that only needs the run's own bookkeeping (a cancel watch, a parent check) pays for one
  small document.
* `codec::{json_to_bson, bson_to_json, encode_key, decode_key}`: the reversible key escaping
  (`$ref`, dotted, empty keys, NUL). Ordinary keys are stored verbatim, so
