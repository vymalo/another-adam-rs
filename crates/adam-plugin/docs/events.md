# adam-plugin: custom events (H5)

| Item | What |
|---|---|
| `EventSpec`, `Visibility` | `EventSpec::new("demo.published")` is version 1, any data, `Visibility::Hooks`. `.published()` makes it `Clients`: it also goes out as `RunEvent::Custom`. `.with_version(n)`, `.with_schema(json)` |
| name rule | `^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*){1,4}$`. The first segment (the namespace) is not in `RESERVED_NAMESPACES`: `run`, `message`, `turn`, `model`, `tool`, `permission`, `question`, `approval`, `compaction`, `child`, `session`, `usage`, `artifact`, `exec`, `hook`, `adam`. Case-insensitive |
| checks | `EventSpec::validate`, `check_event_name`, `declared` (each valid; two of a name equal), `DeclarationError` (`Invalid`). The agent's build runs them |
| bounds | `DATA_MAX` 4 KiB, `STEP_EVENTS_MAX` 16, `TRANSITION_EVENTS_MAX` 256 |
| `Plugin::events` | declares custom events, for the namespaces and the conflict check |
| `HookEvent::custom`, `EventKind::Custom` | what an observer reads: `name()`, `version`, `data` (scrubbed, JSON-bounded). `EventKind::ALL` lists the core catalogue |

## `Subscriptions`

What `Plugin::subscriptions` wants: `core()` (default: every core event, no custom one), `none()`, `all()` (`*`),
`of(["demo.*", "tool.completed"])` (an exact name, `ns.*` or `*`; no core event unless a pattern matches),
`.with(pattern)`.

`Subscriptions::check` and `HookSet::check_events` refuse a **dead** pattern at build: a namespace neither core nor
declared, or an exact core name not in the catalogue. Subscribing to a core name is legal. Declaring one is not.
