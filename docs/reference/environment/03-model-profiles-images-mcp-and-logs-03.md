# Model profiles, images, mcp servers and logs (3)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_CONTEXT_WINDOW` | **deprecated** alias of `DEFAULT_MODEL_CONTEXT_WINDOW`, kept for one minor release (ADR 0088 decision 2): read only when `DEFAULT_MODEL_CONTEXT_WINDOW` is unset, with one warning at startup that names the new variable. Both set to the same value is that value, with the warning; **both set to different values is a startup problem (exit 78)** that names both variables: two answers to one question fail closed. Same bound as the new one | unset |
| `MODEL_INPUT_MODALITIES` | `text` or `text,image`: what the model `MODEL` names can read. With `image`, an image the person sends or a tool returns reaches the model as a `data:` URL part, within the four limits below; without it the model is given one line of text in the image's place. What is sent follows these settings **now**, so changing one changes the prompt once for a conversation that holds images. Never guessed from a model name; it is the model `MODEL` names only, so a subagent on another alias stays text only ([images](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#images-in)) | `text` |
| `MODEL_IMAGE_MAX_BYTES` | the most bytes of one image sent (1 to 4194304) | `1048576` |
