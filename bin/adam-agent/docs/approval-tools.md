# Tools that wait for a yes

`APPROVAL_TOOLS` (`approvals.tools` in the file) names the tools a `chat` agent asks about before each call. Unset, no
tool asks. The `coder` profile does not have it.

| Entry | Holds back |
|---|---|
| `share_text` | that tool of the agent |
| `crm__send` | the tool `send` of the MCP server `crm` |
| `crm__*`, `crm__send_*` | every tool of `crm`, or those that start with `send_` |

| The name | At start |
|---|---|
| is no tool of the agent, or of a server it connects | exit 78, and the message names it |
| belongs to a server the agent does not connect | a warning: a person may attach that server |

The person answers through [`approvals/v1`](../../../docs/reference/extensions/approvals.md), or in words. A subagent and
a schedule have no person to ask, so the call is refused there. Every access tier asks.

After 24 hours without an answer the call is refused and the run goes on. A restart does not reset the time. The limit
holds for a hook program's `ask` too.

The question comes after the deployment's hook programs. A host that builds `WorkerParts` by hand adds `approval_tools`
(`ApprovalTools::default()` asks about nothing).

[Access tiers](access-tiers.md) say what a message may use at all. Back to [adam-agent](../README.md).
