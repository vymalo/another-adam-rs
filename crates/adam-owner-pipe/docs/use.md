# Use

| A directory for the user alone | `make_directory_private` sets a protected DACL with one entry (all access for the user, inherited by what is made in it) on a directory handle. Used by the slot directory of `adam-workspace` |

The crate has no log line and never writes a name, a SID or a descriptor anywhere.

## Use

```rust,ignore
let rule = adam_owner_pipe::OwnerOnly::current_user()?;
let first = rule.create(name, true)?; // fails when the name is taken
let next = rule.create(name, false)?; // the instance for the next client
let client = adam_owner_pipe::open_client(name, &ExpectedOwner::CurrentUser)?; // refuses a squatter
```

`OwnerOnly` exists on Windows only. `validate_name`, `owner_only_sddl` and their errors build everywhere, so their tests run on
Linux.

## What is checked where
