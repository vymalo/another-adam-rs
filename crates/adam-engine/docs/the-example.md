# The example

`examples/chat` is a terminal chat, the smallest application that embeds the engine (the guide:
[Embed adam in an application](../../../docs/how-to/embed-in-an-app.md)):

```sh
MODEL_BASE_URL=https://gateway.example.com/v1 MODEL_API_KEY=... MODEL=my-model cargo run -p adam-engine --example chat
```
