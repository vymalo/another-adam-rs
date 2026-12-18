# File parts

`default_inbound` and `vymalo_inbound` read a message's file parts (`src/files_in.rs`).

**Images.** A `raw` part that is a PNG, JPEG, GIF or WebP (by its bytes) goes in the payload's `images` (`{name, mediaType, data}`): at most `MAX_INBOUND_IMAGES` (4) and `MAX_INBOUND_IMAGE_BYTES` (2 MiB) per message, because the inbox lives in the run's durable state.

**Everything else is one line of text.** Past either cap, any other `raw` part, or a `url` part becomes `[image not shown: ...]`, `[attached: report.pdf (pdf, 84.0 KiB); only images are read]` or `[linked: <url>]`. **A link is never fetched.**

- A message of only a picture is accepted. No text and no image is `invalid params`. A message whose only part is a non-image file (a PDF) is one `[attached: ...]` line.
- A name is a file name before a line quotes it (`adam_runtime::safe_file_name`: letters, digits, `.`, `_`, `-`; every other character `_`; at most 64). A type is a `type/subtype` token.
- Every line is built by `adam_runtime::SystemLine`; a reader of the person's words skips them (`is_system_line`).

Continued in [Data parts and file references](file-data-parts.md).
