# Images

With `MODEL_INPUT_MODALITIES=text,image` (off by default, [environment](../environment.md)) the coder's model is sent the
pictures a person attaches and the ones `read_file` finds.

- **`read_file` of a PNG, JPEG, GIF or WebP** answers `` `shot.png` is an image (image/png, 120.0 KiB, 800×600), shown to you after this result ``. The image follows in the history. A file whose first bytes are not one of those four is read as before (a binary file is "not shown"; an SVG is text). A reference-slot file is a read like any other, with source `workspace`.
- Some models cannot see, and some deployments do not send the source `workspace` (`MODEL_IMAGE_SOURCES`). For both, a PNG is the binary file it always was.
- An image over a limit is a line in the result, never an error ([the lines](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#an-image-the-model-is-not-sent)).
- **`read_files` never offers an image:** a PNG in its `paths` gives one line, `<path>: is a binary file, N bytes, not shown`. `read_file` shows it.
- **After the first step the bytes are in no durable place but the volume:** not in the journal, state or stored record. The one exception is an MCP image of a server with `files: true`, which is also a file artifact and journaled as every artifact is.

Storage: [image storage](image-storage.md). Cleaning: [the janitor](image-janitor.md).
