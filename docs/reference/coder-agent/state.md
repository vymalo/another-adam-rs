# Where state lives

Conversation, journal and run state are in Postgres. Files are under `WORKSPACE_ROOT` (default `/work`):

| Path | Holds |
|---|---|
| `<root>/git/` | shared git mirrors |
| `<root>/workspaces/<run>/<slot>` | workspaces of runs |
| `<root>/coder/<run>.json` | per-run notes: failures counted, last checks, pushed branches, grants |
| `<root>/outputs/<run>/<id>.txt` | **kept output** of long commands and MCP results: scrubbed of the process's secrets, read with `read_output`, removed with the run |
| `<root>/images/<scope>/<sha256>.<ext>` | **images** the model sees, per conversation ([images](images.md)) |

**Git is the durable artifact.** A lost database loses the run ledger, not the pushed branches or pull requests.
