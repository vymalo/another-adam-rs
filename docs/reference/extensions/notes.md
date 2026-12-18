# Extensions: what to read from it

- **A listed URI is a promise for every file the agents can send.** A file over the inline threshold goes to the bucket by reference. The threshold is the folder's `limits.max_inline_upload_bytes`, else `UPLOADS_INLINE_MAX_BYTES`, else 10 MiB. This needs a message of the conversation that activated `uploads/v1`, and a run that holds a thread-tools grant. Otherwise it is refused, never
  inlined. Where the run cannot upload, inline stays 4 MiB, and a threshold under 4 MiB refuses a larger file. Closes the
  agents' side of [#282](https://github.com/vymalo/another-adam-rs/issues/282) and row 10 of the parity table (kept by the maintainers). The orchestrator's
  side is built; end-to-end through it is not (proven on a fake thread-tools endpoint and a mock bucket).

More: [conditional rows and tiers](notes-2.md).
