# Files sent by reference

`Artifact::upload_ref` is a file that went to the bucket (`uploads/v1`): no bytes, the id the orchestrator issued.
`by_reference_line()` is the line the model reads: name and type, never the id.

- `ReceivedFiles::plan(claimed, bytes)` names a file as `share` would: checked media type, `<stem>-<hash>.<ext>`.
- `admit_upload` counts one more file, but not bytes, since a file by reference holds none.
- `share_upload(artifact)` keeps it.
