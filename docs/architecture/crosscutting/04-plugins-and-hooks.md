# Plugins and hooks

A hook decides at a fixed point of the agent loop. `adam-plugin` holds the vocabulary: `Plugin`, `Decision`, `HookSet`. `adam-hook-exec` adds a program on stdio behind the same trait.

| Point | A hook may |
|---|---|
| `message_received` | allow, rewrite or refuse a message before the model sees it |
| `model_request` | rewrite temperature, token bound, metadata or headers, or stop the run |
| `compaction_before` | add context to the summary request, or deny it |
| `before_tool` | rewrite the call, refuse it, ask a person, or stop the run |
| `after_tool` | rewrite what the tool answered |
| `run_ending` | keep the run going, with a reason |

* **The first decision other than `Continue` wins.** At `before_tool` an `Ask` lets later plugins decide; a later `Deny` or `Stop` wins.
* **A hook fails closed.** An error, panic or missed deadline refuses. A transient failure is retried in the same step, then refused.
* **A replay asks no hook again.** `adam-llm-agent` records the verdict in the journaled step.
* **Programs are the deployment's.** `adam-service` reads `ADAM_HOOKS_FILE`; `HOOKS_ALLOW_PROGRAMS=true` lets the process run them. An agent file names compiled plugins only.
* **A command's environment is not a plugin point.** It is `adam_workspace::ExecHook`.
