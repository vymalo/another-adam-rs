# Optional a2a features, signing, traces and notifications (13)

| Variable | Meaning | Default |
|---|---|---|
| `DEFAULT_LOCALE` | the agent's default language, one well-formed BCP 47 tag (at most 64 bytes): the card lists `locale/v1` with it (ADR 0069). Unset: the card lists nothing. A malformed tag: a startup problem, exit 78. Read by every role that serves A2A. In the chart: `config.extraEnv` | unset |
