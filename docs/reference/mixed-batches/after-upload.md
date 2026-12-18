# Create, poll, download, cancel

**`POST {base}/batches`**, sent for `U`, has these rules. `input_file_id` must be a stored, verified file. `metadata.adam_manifest_sha256` must
equal the stored SHA-256 of `M` (`sha256_hex(M)`). `completion_window` is `24h` and `endpoint` is `M.endpoint`. The batch id is
bound to the file's runs.

**Poll, download, cancel** (`GET /batches/{id}`, `GET /files/{id}/content`, `POST /batches/{id}/cancel`) are sent for the
calling run `R`, allowed only when `R` is one of the batch's runs.

**The gateway must filter the output and error files to the lines whose `custom_id` belongs to `R`.** The file holds every
run's answer, and `R` must not read another's (this crate reads its own line by `custom_id`, so a filtered file works).

A `POST /batches/{id}/cancel` reaches the gateway only when every line of the batch is cancelled, so it is allowed to any run
of the batch.
