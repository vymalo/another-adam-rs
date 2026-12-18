# The agent folder and export (5)

| Variable | Meaning | Default |
|---|---|---|
| `MEMORY_PROMOTION_URL` | `a2a` only: the delegate's A2A endpoint, `https`, or `http` on a loopback host (`localhost`, `127.0.0.1`, `[::1]`); credentials in the URL are refused. File key `memory.promotion.url`. **Exit 78:** missing with `a2a`, a bad URL, or set beside `builtin`. Never logged | (none) |
| `MEMORY_PROMOTION_TOKEN` | `a2a` only: the delegate's bearer token; never logged or shown by `Debug`, and scrubbed from run steps like any variable named `*_TOKEN`. File key `memory.promotion.token`, a secret: the file holds a reference (`${VAR}` or `${file:/path}`), never the value, and the chart keeps it in a Secret. **Exit 78:** missing with `a2a` (no token means no delegation), or set beside `builtin` | (none) |
| `MEMORY_PROMOTION_TIMEOUT` | how long one pass may take before it is abandoned and counted as failed (the watermark does not move; the next due time tries again): whole numbers with a unit, largest first (`30s`, `10m`, `1h30m`); a bad value is exit 78. File key `memory.promotion.timeout`. Read with `builtin` or `a2a` | `10m` |
