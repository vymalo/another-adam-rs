# Write an agent: MCP

Part of [what goes in the folder](what-goes-in-the-folder.md).

* Credentials go in `headers` as `${VAR}`. `tools` is an allow-list. `"optional": true` lets a server be down.
* `"files": true` hands the images and documents its tools return to the person as files of the run.
* Which kinds of server are allowed is the **deployment's** decision (`MCP_ALLOW_STDIO`, `MCP_ALLOW_INSECURE`,
  `MCP_ALLOW_URL_VARS`). `ADAM_EXTRA_MCP_FILE` adds servers without copying the folder.
* `"when": {"keywords": ["..."]}` makes a server one group, loaded by `load__group__<server>`. Its name is lowercase
  letters and digits with single underscores, at most 40 characters.
* `timeoutSecs` and `connectTimeoutSecs` are capped by the deployment. `"instructions": false` keeps the server's
  self-description out of the instructions; `"prompts": false` stops its prompts becoming `/<server>__<prompt>`.

[Reference](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/agent-files.md#timeouts-instructions-and-prompts).

Next: [commands and plugins](commands-and-plugins.md).
