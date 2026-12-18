# Example

```yaml
a2a:
  public_url: https://agent.example.test/a2a
  catalog:
    base_url: https://agent.example.test
    apis:
      - anchor: /a2a
        title: Agent A2A
        service_desc:
          - { href: /.well-known/agent-card.json, type: application/json }
        service_doc:
          - { href: /docs, type: text/html }
        status:
          - { href: /healthz }
```

`GET /.well-known/api-catalog` answers `200` with `content-type: application/linkset+json; profile="…rfc9727"`, `cache-control:
public, max-age=300`, an `etag` and:

```json
{"linkset":[
  {"anchor":"https://agent.example.test/.well-known/api-catalog",
   "item":[{"href":"https://agent.example.test/a2a","title":"Agent A2A"}]},
  {"anchor":"https://agent.example.test/a2a",
   "service-desc":[{"href":"https://agent.example.test/.well-known/agent-card.json","type":"application/json"}],
   "service-doc":[{"href":"https://agent.example.test/docs","type":"text/html"}],
   "status":[{"href":"https://agent.example.test/healthz"}]}
]}
```
