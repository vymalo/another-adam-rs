# The messages

**hello**, from adam:

```json
{"type":"hello","protocol":"adam-hooks/1","name":"policy","version":1,
 "points":{"decide":["tool.before"],"observe":["tool.completed"]}}
```

**hello**, from the program (`name` and `version` are yours; only `protocol` is checked):

```json
{"type":"hello","protocol":"adam-hooks/1","name":"my-policy","version":3}
```

**event**, from adam:

```json
{"type":"event","id":"7","mode":"decide","key":"policy/tool.before/7",
 "point":"tool.before","deadline_ms":2000,
 "payload":{"tool":"run_command","arguments":{"command":"git push"}}}
```

`mode` is `decide` (your answer is the verdict) or `observe` (you may only say `continue`). For a deciding point `key` is
`<plugin>/<point>/<id>`, unique for the process's life and **not** the journal's key: a replay sends no request. So there is
nothing to deduplicate on. For an observer, `key` is the event's own key, stable across replays: deduplicate on it if you
write elsewhere.

**reply**, from the program:

```json
{"type":"reply","id":"7","verdict":"deny","reason":"pushing is not allowed here"}
```

**shutdown**, from adam: `{"type":"shutdown"}`.
