# The agent folder and export (11)

**Known gap:** the pass reads the agent's own L1 scope (the caller `-`), not each caller's. If the L1 or the L2 could not be opened or reached at start, the pass is not scheduled and one error line says so. The pass runs as a scheduled run (a parked run, ADR 0060) whose state holds the watermark. Read by the worker roles of `adam-agent` and of `adam-coder`; a `control-plane` reads none of them

## Export (`adam-agent export`, with either profile)

The `export` command writes runs as training records (ADR 0087).
It reads `DATABASE_URL`, `ADAM_AGENT_DIR`, `ADAM_EXTRA_MCP_FILE` and the variable below, and requires no model, GitHub
or A2A variable. It scrubs from every record the database's password, the value of every variable named like a secret
(`*_KEY`, `*_TOKEN`, `*_SECRET`, `*_PASSWORD`, ...) and of every variable the agent's `mcp.json` reads.

| Variable | Meaning | Default |
|---|---|---|
| `EXPORT_PSEUDONYM_KEY` | the key the run, parent and conversation ids are pseudonyms under (HMAC-SHA256), read as bytes: two exports under one key link, and without it no pseudonym leads back to the store. **A secret**: keep it as one. Set and empty is exit 78 | unset: a random key for each export, said in the log; its ids link to nothing else |
