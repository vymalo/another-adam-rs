# Environment variables

The one binary, `adam-agent`, is configured by the environment, and optionally by a file under it (ADR 0099). Its profile `ADAM_PROFILE=chat|coder` picks which settings it reads (ADR 0109). The pages list every variable.

## Settings, the file and the store

- [Continued (1)](environment/00-environment-01.md)
- [Continued (2)](environment/00-environment-02.md)
- [The store DATABASE_URL selects](environment/00-environment-03.md)
- [Continued (4)](environment/00-environment-04.md)

## The pages

The variables are on these pages, in this order:

1. [The store, the server and the limits](environment/01-the-store-the-server-and-the-limits.md)
2. [The model gateway](environment/02-the-model-gateway.md)
3. [Model profiles, images, MCP servers and logs](environment/03-model-profiles-images-mcp-and-logs.md)
4. [Optional A2A features, signing, traces and notifications](environment/04-a2a-features-signing-traces-and-notifications.md)
   - [The check of a call on `/rpc`, and who the user is](environment/04-the-check-of-a-call-on-rpc.md)
   - [The person's lease key](environment/04-the-person-lease-key.md)
5. [The agent folder and export](environment/05-the-agent-folder-and-export.md)
6. [The coder](environment/06-the-coder.md)
7. [The egress proxy, the git sandbox and the local stack](environment/07-the-egress-proxy-git-sandbox-and-local-stack.md)
