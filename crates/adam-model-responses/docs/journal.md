# adam-model-responses: journal size

A turn is journaled with the provider's items (opaque, never logged or shown). The size is at most the raw items, plus the neutral text and arguments, plus 512 bytes of binding. The encrypted blob dominates and its size is the provider's. Measured with 2, 8 and 32 KiB blobs, a turn costs the blob plus about 0.8 KiB.
