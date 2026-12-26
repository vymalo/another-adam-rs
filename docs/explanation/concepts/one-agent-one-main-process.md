# Concepts: one agent, one main process

Part of [concepts](../concepts.md).

An agent is a single main process. It may have subprocesses (a run's commands, an MCP server), never a second main process over the same local state. An exclusive lock holds state in a folder or file (the memory folder `SI_MEMORY_DIR`, a SQLite file). A second process on the same folder stops at startup (exit 78) and names it.

A memory in the agent's own PostgreSQL (`SI_MEMORY_STORE=database`) has no folder and no such lock: replicas of one agent share it, and each change locks what it touches.

More capacity is more agents, each with its own folder, over the one shared run store; never two processes on one
folder. The chart follows the rule: a memory claim cannot be shared by several replicas
([chart README](../../../deploy/coder/docs/memory-folder.md)).
