# Schedules: a firing

A firing is a run of the root agent under `fired_run_id`, in `fired_conversation_id`, kind `message` (`FIRING_KIND`),
with this payload:

```json
{"text": "<prompt>", "schedule": {"name": "..", "due": "..", "missed": 0}, "context": {"adam.unattended": true}}
```

Nobody answers it, nor its children, which inherit the key. An `LlmAgent` reads it as a person's message.

`created` is false when the run already existed (another scheduler or a replay fired first) or the start was refused,
in which case `error` says why.
