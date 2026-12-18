# A first program

Refuses `git push`, lets everything else through:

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

An embedding host starts it with `Config`. `adam-agent` and `adam-coder` read the file `ADAM_HOOKS_FILE` names (with
`HOOKS_ALLOW_PROGRAMS=true`) and start the programs whose `agents` names the root they serve. The set is installed on every
agent of that assembly, the root and each subagent, before the plugins their files name (ADR 0050, slice P2). Nothing is
read from an agent's folder or a repository. The Helm chart mounts the file and programs from a ConfigMap
(`config.hooks.configMap`, [the chart](../../../deploy/coder/README.md#hook-programs), slice P3).
