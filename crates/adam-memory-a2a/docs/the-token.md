# The token

`Delegate::new(url, SecretString)` is the only way in, so there is no pass without a URL and a token. The token is exposed
once, to the `Authorization: Bearer` interceptor; it is in no `Debug`, error or log line (a test reads the logs of passes
that succeed and fail), and no redirect is followed. Only interfaces of the card on the configured origin are called, so
the token goes only where it was configured.

## Use

```rust,ignore
let delegate = Delegate::new("https://judge.example.com", SecretString::from(token))?
    .timeout(Duration::from_secs(600));
let pass = A2aPass::new(local, memory.clone(), lesson_settings, delegate).scope_label("my-scope");
```

`local` is a `PassLocal`; `lesson_settings` is what `memory` was built with. Both binaries build their pass with `build_pass(settings, PassParts)`, which makes the built-in pass or this one from the
deployment's `PromotionSettings` and runs it as a scheduled run (`adam_service::with_promotion`). `PassParts::evidence` is the
store `MEMORY_URL` names in the binaries (`adam_service::promotion_evidence`), so several processes agree on a candidate; `None`
files the evidence in the process's own memory (one process is one L1 scope; a restart forgets it).
