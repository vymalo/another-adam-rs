# Rules

| `get_or_init(&once_cell, \|\| value)` | `OnceCell::get_or_init` for code with no `await`: the `init` runs at most once, even when threads arrive together |
| `Lazy::new(\|\| value)` | A `static` filled on first use (`static X: Lazy<Cell<u32>> = Lazy::new(\|\| Cell::new(0))`), read through `Deref`; the function runs at most once, as for `get_or_init` |
| `OnceCell` | `tokio::sync::OnceCell`, re-exported, for a `static` (`OnceCell::const_new()`) |

## Rules
