# What goes on the wire (5)

The binding of a turn is **model alias, wire and endpoint**. The endpoint id is `anthropic:` and a
fingerprint of the base URL (the path is not part of it), so one URL on two wires is two bindings.
The blocks of a turn are kept in `ProviderTurn::items` (stamped by the client) and go back only to
the same binding; on any other the request is rendered from the neutral fields, so a switch loses
the thinking and nothing else. A modified thinking block is a `400`, which is why they are never
rebuilt from the neutral fields.
