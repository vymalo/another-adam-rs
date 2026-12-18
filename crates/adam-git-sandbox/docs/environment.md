# adam-git-sandbox: the environment

The server starts from an empty environment and a fixed `PATH` (`/usr/local/bin:/usr/bin:/bin`). It adds only these variables from the request:

- locale and zone: `LANG`, `LANGUAGE`, `LC_ALL`, `TZ`; and `HOME`.
- repository and author: `GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_NAMESPACE`, `GIT_CEILING_DIRECTORIES`, `GIT_AUTHOR_*`, `GIT_COMMITTER_*`.
- behaviour: `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM`, `GIT_TERMINAL_PROMPT`, `GIT_OPTIONAL_LOCKS`, `GIT_NO_REPLACE_OBJECTS`, the pathspec switches.

**Never allowed**, whatever the client sends:

- `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`, `GIT_CONFIG_VALUE_<n>`, `GIT_CONFIG_PARAMETERS`: how the coder hands a token to a command. A command that carries one cannot reach the sandbox by mistake.
- `GIT_EXEC_PATH`, `GIT_ASKPASS`, `SSH_ASKPASS`, `GIT_SSH*`, `GIT_PROXY_COMMAND`, `GIT_EDITOR`, `GIT_PAGER`, `GIT_EXTERNAL_DIFF`, `GIT_TEMPLATE_DIR`, `GIT_TRACE*`, `TMPDIR`.
- Proxies, certificates and every other variable.

Both ends apply the list. The client does, so a secret never leaves its process. The server does, because it does not trust its client.

On Windows a name is case-insensitive (`Home` is `HOME`) and kept once in the list's spelling. A name with a non-ASCII letter is never allowed.
