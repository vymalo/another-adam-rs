# adam-mcp: pictures for the model

An `Image` block of a result reaches the model only when:

- `MODEL_INPUT_MODALITIES=text,image`, **and**
- `mcp` is in `MODEL_IMAGE_SOURCES`. It is off by default: a call can carry expanded credentials, and an image is not scrubbed.

Then `keep_image` admits it under the run's `MODEL_IMAGE_*` limits. It rides on the result (`ToolOutput::images`) and the text says `[image shown to you after this result: ...]` or a stand-in line. A model that cannot see gets `[image not included: image/png]`, as before.

With `files: true` the image is also shared as a file. Both lines name the same SHA-256, and the run keeps the bytes once.

Over 4 MiB (measured on the base64 length, before decoding) or not base64 gives a line, never an error. The declared media type is cut to media-type characters, at most 64, before a line quotes it.
