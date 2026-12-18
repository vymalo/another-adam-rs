# The fake agent

```rust
use adam_acp::{AcpClient, AcpCommand, AcpUpdate, ClientPolicy};
use futures::StreamExt as _;

let dir = std::path::Path::new("/work/tree");
let client = AcpClient::spawn(AcpCommand::opencode(dir), ClientPolicy::new(dir)).await?;
let session = client.new_session(dir, vec![]).await?;
let mut turn = session.prompt("create hello.txt containing hi".into());
while let Some(update) = turn.next().await {
    if let AcpUpdate::TurnEnded { stop_reason } = update? {
        println!("done: {stop_reason}");
    }
}
client.shutdown().await?;
```

What the client answers for the agent: `fs/read_text_file` and
`fs/write_text_file` only under `ClientPolicy::fs_root` (writes are
idempotent), `session/request_permission` per `PermissionMode`, everything
else (`terminal/*`, ...) with `method_not_found`. Symlink and `..` escapes
out of `fs_root` are refused.

## The fake agent
