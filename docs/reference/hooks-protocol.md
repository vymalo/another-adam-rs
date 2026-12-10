# The `adam-hooks/1` protocol

A **hook program** is a process that decides what an adam agent may do, in a language you choose: a
policy in Python, a check in Go, a shell script. It speaks one JSON object per line on its stdin and
stdout, and adam runs it behind the same `Plugin` trait a compiled hook uses
([ADR 0050](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0050-hooks-around-the-agent-loop-compiled-first-and-programs-second.md),
slice P1). This page is the contract; the Rust implementation is the `adam-hook-exec` crate.

A program never sees a run's context, a secret, or the environment of the process that started it. A
program that cannot answer in time never lets an action through: adam refuses the call.

## The exchange

```mermaid
sequenceDiagram
    participant A as adam (adam-hook-exec)
    participant P as your program
    A->>P: hello
    P-->>A: hello
    A->>P: event (id, mode, key, point, deadline, payload)
    P-->>A: reply (id, verdict, reason, the rewrite)
    A->>P: shutdown
```

1. adam starts the program, clears its environment, and writes `hello`.
2. The program answers `hello` within **5 seconds**, naming `adam-hooks/1`. No answer, or another
   protocol, and adam refuses to start: a binary exits with code 78.
3. For each hook call, adam writes one `event` and waits for its `reply` — **2 seconds** by default,
   at most 30. Replies may come in any order; each names the `id` it answers.
4. At the end, adam writes `shutdown`. A program that does not exit is killed.

One JSON object per line, at most **256 KiB** each way. A member adam does not know is ignored, so a program may
add its own; a line that is not JSON is a broken program (see *When it fails*).

**The host's own deadline is separate.** `adam-hook-exec` gives a call 2 s, but the `HookSet` it is installed in
has its own deadline (1 s by default) and measures it after the hook returns: a host that wants the protocol's
2 s must build the set with `HookSet::with_limits` and a deadline at least as long.

## The messages

**hello**, from adam:

```json
{"type":"hello","protocol":"adam-hooks/1","name":"policy","version":1,
 "points":{"decide":["tool.before"],"observe":["tool.completed"]}}
```

**hello**, from the program (the `name` and `version` are yours; only `protocol` is checked):

```json
{"type":"hello","protocol":"adam-hooks/1","name":"my-policy","version":3}
```

**event**, from adam:

```json
{"type":"event","id":"7","mode":"decide","key":"policy/tool.before/7",
 "point":"tool.before","deadline_ms":2000,
 "payload":{"tool":"run_command","arguments":{"command":"git push"}}}
```

`mode` is `decide` (your answer is the verdict) or `observe` (you may only say `continue`). For a deciding
point, `key` is `<plugin>/<point>/<id>`: unique for the life of the process, and **not** the journal's key — a
replay sends no request at all, so there is nothing to deduplicate on. For an observer, `key` is the event's own
key, which is stable across replays: deduplicate on it if you write elsewhere.

**reply**, from the program:

```json
{"type":"reply","id":"7","verdict":"deny","reason":"pushing is not allowed here"}
```

A `rewrite` carries the member its point rewrites: `arguments` for `tool.before`, `text` for
`tool.after` and `message.received`, `context` for `compaction.before`, and `temperature`, `top_p`,
`max_output_tokens`, `metadata`, `headers` or `extra_body` for `model.request`.

**shutdown**, from adam: `{"type":"shutdown"}`.

## The points

| Point | Payload | Your verdicts | A `rewrite` carries |
|---|---|---|---|
| `message.received` | `text`, `files` (name, media type, size, reference — never the bytes) | `continue`, `deny`, `rewrite` | `text` |
| `tool.before` | `tool`, `arguments` | `continue`, `deny`, `ask`, `stop`, `rewrite` | `arguments` |
| `tool.after` | `tool`, `text` | `continue`, `deny`, `stop`, `rewrite` | `text` |
| `model.request` | `kind` (`turn` or `compaction`), `temperature`, `top_p`, `max_output_tokens`, `metadata`, `headers`, `extra_body` | `continue`, `stop`, `rewrite` | the member to change |
| `compaction.before` | `context` | `continue`, `deny`, `stop`, `rewrite` | `context` |
| `run.ending` | `text`, `continuations` | `continue`, `deny` (keep going), `stop` | nothing |

`deny` refuses the action and the run goes on with your reason. `ask` parks the run for a person's
approval (`tool.before` only). `stop` fails the run with your reason. `deny` at `run.ending` keeps
the run going, and your reason is what the model reads next.

An **observer** point is an event of the catalogue (`run.started`, `tool.completed`, `model.failed`,
…), an exact name, `ns.*`, or `*`. Its payload is the event: `kind`, `name`, `header` (`key`, `run`,
`root_run`, `agent`, `at`), `fields` and `cut` (the fields that were shortened). An observer that
answers anything but `continue` is refused and counted as a failure.

## What a program sees, and what it does not

- **The environment is empty**, then `PATH`, `HOME`, `LANG`, `TMPDIR` (and `SystemRoot`, `TEMP`,
  `USERPROFILE` on Windows), then the variables the deployment configures. Never a model key, a
  database URL or an A2A token.
- **Payloads are scrubbed** with the deployment's redactor. A rewrite that would touch a scrubbed
  span is refused, so a program cannot put a redaction marker back into a real call.
- **stderr is logged**, scrubbed, at debug level.
- **No run context**: no store, no history, no model, no secret.
- **An empty private directory** is its working directory — the adapter makes one (mode 0700, removed when the
  program goes) unless the deployment names one.
- **Actions are not built yet.** A reply with a non-empty `actions` — deciding or observing — is refused
  (`Unsupported`) rather than silently ignored ([ADR 0050](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0050-hooks-around-the-agent-loop-compiled-first-and-programs-second.md),
  slice H1d).

## When it fails

| What happened | What adam does |
|---|---|
| No reply before the deadline | the call is refused transiently: the transition is retried, then the run fails |
| Three deadlines in a row | the program is killed and restarted with a backoff of 1 s, doubling to 30 s |
| A line that is not JSON, an unreadable reply | the program is killed at once and restarted with the same backoff; the call is refused |
| The program exits | its deciding points are transient until it is back; then it is restarted |
| A verdict the point does not allow | the call is refused (`Invalid`), and a person's reason says which |

While a program is down, every deciding point is `Transient`: a policy that cannot decide stops
calls, it never lets them through.

## A first program

This one refuses `git push` and lets everything else through:

```python
import json, sys

for line in sys.stdin:
    message = json.loads(line)
    if message.get("type") == "hello":
        print(json.dumps({"type": "hello", "protocol": "adam-hooks/1", "name": "no-push"}), flush=True)
    elif message.get("type") == "event":
        arguments = message["payload"].get("arguments")
        command = arguments.get("command", "") if isinstance(arguments, dict) else ""
        command = command if isinstance(command, str) else ""
        verdict = {"verdict": "deny", "reason": "pushing is not allowed here"} if "git push" in command \
            else {"verdict": "continue"}
        print(json.dumps({"type": "reply", "id": message["id"], **verdict}), flush=True)
    elif message.get("type") == "shutdown":
        break
```

It is started with `Config` in an embedding host. `adam-agent` and `adam-coder` do that for a
deployment: they read the file `ADAM_HOOKS_FILE` names (with `HOOKS_ALLOW_PROGRAMS=true`) and start
the programs whose `agents` names the root they serve — the set is then installed on every agent of
that assembly, the root and each subagent — when they start, so the agent and its subagents run them
before the plugins their files name (ADR 0050, slice P2). Nothing is read from an agent's folder
or a repository. The Helm chart mounts the file and its programs from a ConfigMap you name
(`config.hooks.configMap`, [the chart](../../deploy/coder/README.md#hook-programs), slice P3).

The invariants to check, the test behind each claim and what is not built yet:
[hook programs, for agents](../../.agents/docs/reference/hooks-protocol.md).
