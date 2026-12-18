# Decisions: runtime and storage

Runs, the journal, stores and time. The text of each ADR is private to the maintainers; see the [index](../09-architecture-decisions.md).

| ADR | Title |
|---|---|
| 0001 | Library first: host roles in `adam-host` |
| 0002 | Workspace placement as a closed enum |
| 0003 | A new task continues the conversation of the task it references |
| 0004 | Agent folders are read at run time, at startup |
| 0005 | One binary serves any agent folder (`adam-agent`) |
| 0051 | A NUL is stored as the replacement character |
| 0053 | SQLite, a store service, a database per agent and a static coder |
| 0055 | A run's state is a head and an append-only transcript |
| 0057 | Time is jiff, with the bytes chrono wrote |
| 0060 | Schedules are parked runs |
| 0061 | A step names its retry policy |
| 0062 | A race of steps records its winner |
| 0073 | A conversation keeps its repository slots |
| 0074 | A folder agent can sleep, and wait on a named queue |
| 0076 | A run records the journal epoch it started on, and a worker steps only the epochs its code can replay |
| 0078 | An agent's SQLite store is replicated per commit, and a new machine resumes a run from the copies |
| 0082 | The SQL adapters keep their rules in the database |
| 0092 | The database pool is the host's setting, and a transaction-mode pooler is supported |
| 0094 | The adapters are thin: every store operation is a database procedure, and writes are serialized in the database |
