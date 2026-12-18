# Files from a server: `"files": true`

Set it on a server whose answers are pictures or documents, such as a headless browser. Each image, audio clip and embedded blob in its results becomes a file artifact of the run. It is one A2A `raw` part with `mediaType` and `filename`, as `share_file` gives in the coder.

- The name is the tool plus a hash of the bytes (`browser_screenshot-3fa2c19b.png`), so two screenshots never collide.
- The model reads one line: `Shared browser_screenshot-3fa2c19b.png (84.0 KiB, image/png). To show it in your answer, write ![description](browser_screenshot-3fa2c19b.png).` For an image it also learns the SHA-256, for a `questions` attachment or a `show` `Image` block.
- A file is at most 4 MiB, a run shares at most 6 MiB, and a subagent's files stay on its run.
- Without the key a file is described in a line and no byte is kept.

ADR 0033. Rules: [`adam-mcp`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-mcp/README.md#files-files-true).

Back to [adam-agent](../README.md).
