# A data part is a marked line

A data part of an A2A message reaches the model as one line that says it is data:

```text
[data application/json: {"title":"Pricing"}]
```

- The JSON is on one line, at most 4 KiB; a longer one is cut and ends with `...`.
- A control or format character (line break, direction mark) becomes a space, so nothing in the data can end the line or open
  a fence.
- The type is the part's own, cleaned to `type/subtype`; no type means `application/json`.
- The agent reads it as data, never as the person's words: a title inside it cannot pose as an instruction.

`default_inbound` and `vymalo_inbound` both write it. A data part of `application/vnd.vymalo.file-ref+json` names a file and
is never a data line ([file reference](file-ref.md)).
