# adam-service: image settings

| Variable | Range | Default |
|---|---|---|
| `MODEL_INPUT_MODALITIES` | `text` or `text,image` | |
| `MODEL_IMAGE_MAX_BYTES` | 1 to 4,194,304 | 1 MiB |
| `MODEL_IMAGE_MAX_COUNT` | 1 to 32 | 8 |
| `MODEL_IMAGE_MAX_SIDE` | 64 to 16,384 | 4,096 |
| `MODEL_IMAGE_SOURCES` | a subset of `person`, `workspace`, `mcp` | `person,workspace` |

They become `ModelConfig::images` and, through `ModelConfig::client`, `OpenAiCompatible::with_input_modalities`, for
the alias `MODEL` only. `ModelConfig` gained a field: a literal needs `images: None`. The table of every variable is
[environment](../../../docs/reference/environment.md).

Startup problems (exit 78, naming the variable):

- an image variable set while the modalities lack `image`;
- `MODEL_OUTPUT_MODALITIES` with `image` (not built for any provider);
- `MODEL_IMAGE_MAX_BYTES` times `MODEL_IMAGE_MAX_COUNT` over 32 MiB (`IMAGE_REQUEST_MAX_BYTES`), because a request
  resends every admitted image.
