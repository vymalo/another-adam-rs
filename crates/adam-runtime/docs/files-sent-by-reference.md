# Files sent by reference

`Artifact::upload_ref` is a file that went to the bucket (`uploads/v1`): no bytes, the id the orchestrator issued; `Artifact::by_reference_line()` is the line the model reads for it (name and type, never the id). `ReceivedFiles::plan(claimed, bytes)` names a file as `share` would (the checked media type and `<stem>-<hash>.<ext>`), `admit_upload` counts one more file of the result (a file by reference holds no bytes, so the run's byte budget does not apply) and `share_upload(artifact)` keeps it. Additive; nothing existing changes.

## Features and environment

No Cargo features, no environment variables at runtime.
