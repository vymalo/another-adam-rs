# The upload: request and manifest

**`POST {base}/files`**, `multipart/form-data`, parts in this order:

| Part | Content |
|---|---|
| `purpose` | `batch` |
| `adam_manifest` | the manifest `M`, UTF-8 JSON (`application/json`) |
| `file` | the JSONL file `J` (`application/jsonl`) |

Headers: `X-Run-Id: U` (the run of the first line; it must be one of `M`'s runs), `Prompt-User-Signature` and
`Prompt-Binding`. **The batch-level proof is that pair**: the person's envelope and the preimage of its payload (owner's
decision, 2026-12-03). It covers no body: it names the person's message, not the bytes.

The manifest `M` is compact JSON; its hash is over its exact bytes, so no canonical form is needed:

```json
{
  "version": 1,
  "endpoint": "/v1/responses",
  "created": 1796000000,
  "window_secs": 10,
  "jsonl_sha256": "<hex SHA-256 of J>",
  "lines": [
    {
      "custom_id": "run-a/model:1",
      "run": "run-a",
      "body_sha256": "<hex SHA-256 of this line's body bytes>",
      "proof": {
        "prompt_user_signature": "<run-a's Prompt-User-Signature for this line>",
        "prompt_binding": "<run-a's Prompt-Binding for this line>"
      }
    }
  ]
}
```

`lines[i]` is line `i` of `J`. `custom_id` is the run's job key, unique in the file.
