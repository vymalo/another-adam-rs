# What a command gets (2)

  `GIT_TERMINAL_PROMPT`, `GIT_OPTIONAL_LOCKS`, `GIT_NO_REPLACE_OBJECTS`, the pathspec switches). **Not allowed**, whatever the
  client sends: `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_<n>`, `GIT_CONFIG_VALUE_<n>` and `GIT_CONFIG_PARAMETERS` (the way the coder
  hands a token to a command, so a command that carries one cannot reach the sandbox by mistake), `GIT_EXEC_PATH`, `GIT_ASKPASS`,
  `SSH_ASKPASS`, `GIT_SSH*`, `GIT_PROXY_COMMAND`, `GIT_EDITOR`, `GIT_PAGER`, `GIT_EXTERNAL_DIFF`, `GIT_TEMPLATE_DIR`, `GIT_TRACE*`, `TMPDIR`,
  proxies, certificates and every other variable. Both ends apply the list: the client so that a secret never leaves its process, the
  server because it does not trust its client. The server starts from an empty environment, so nothing of the server's own is inherited.
* **The process** is the server's `git` in a process group of its own, with the client's input and the output going back as frames.
