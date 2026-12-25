# Extensions: files and revisions

Contract links are `https://vymalo.github.io/another-agentic-system/api/<name>`. [Back](../extensions.md).

| Extension | URI | Listed | Served | Contract |
|---|---|---|---|---|
| File references | `https://agents.vymalo.com/a2a/extensions/file-refs/v1` | coder: when the model wire is `responses` (default); folder agent: never needed, no activation | yes: a data part `application/vnd.vymalo.file-ref+json` becomes a file part; a malformed one refuses the message. The card lists file types in `defaultInputModes` | `file-refs-v1` |
| Promotion | `https://agents.vymalo.com/a2a/extensions/promotion/v1` | never: the **delegate** declares it | yes, client side: `A2aPass` (`adam-memory-a2a`) reads the delegate's card and sends nothing without it. `dev/promotion-delegate` declares it (`cargo xtask dev e2e promotion` runs a pass); no shipped agent serves it | none yet; ADR 0096 |
| Revision activity | `https://agents.vymalo.com/a2a/extensions/revision-activity/v1` | never: an HTTP route, not a card entry | yes: `GET /internal/activity/revision`, same bearer; epochs and open runs this build can step, counts only | none; ADR 0083 |
| Uploads | `https://agents.vymalo.com/a2a/extensions/uploads/v1` | always | yes: the coder's `share_file`, a folder agent's `share_text` (opt-in in `tools:`) and the files of a `files: true` MCP result go by reference over the inline threshold | `uploads-v1` |
