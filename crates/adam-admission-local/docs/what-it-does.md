# What it does

ADR 0065
decision 3, the row `LocalAdmission`.

## What it does

```rust
use std::sync::Arc;

use adam_admission_local::LocalAdmission;
use adam_budget::{Budget, DynAdmission, Ratio};

let budget = Budget::builder()
    .runs(2)
    .tool_calls(4)
    .model_calls(2)
    .per_conversation_share(Ratio::HALF)
    .build();
let admission: DynAdmission = Arc::new(LocalAdmission::new(budget));
```
