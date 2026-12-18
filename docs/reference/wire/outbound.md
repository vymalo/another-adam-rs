# What an adam agent sends

| Call | Today | Target |
|---|---|---|
| Another agent of ours, as a remote subagent | standard A2A, JSON, bearer | the signed binding, when the configuration marks it first-party |
| The memory promotion delegate | standard A2A, JSON, bearer | the signed binding, when first-party |
| The orchestrator's thread tools | MCP JSON-RPC in JSON, detached `Request-Signature` | MCP over the compact signed wire, inner CBOR |
| Model endpoint, `MODEL_AUTH=leaf` | compact signed wire around a JSON body; SSE answers | inner CBOR and `Accept: application/cbor-seq`, once the endpoint takes it |
| Model endpoint, `MODEL_AUTH=injector` | a JSON body | the same move, through the injector |
| A provider's model endpoint with a key | the provider's JSON | unchanged: third-party |
| Other MCP servers, push targets, GitHub, OAuth, OTLP, Kubernetes, presigned uploads | each one's own protocol | unchanged |
