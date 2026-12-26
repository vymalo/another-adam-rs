# Optional a2a features, signing, traces and notifications (8)

| Header | Content |
|---|---|
| `Prompt-Binding` | the base64url CBOR preimage of the envelope's payload, from the `binding` member (at most 1,368 characters, 1 KiB decoded) |
| `Project-Pledge` | only in a project whose owner pays: the statement the owner's device signed, from the `pledge` member (at most 1,024 characters) |

The agent checks only their shape. The gateway recomputes the payload from the binding, checks its age and verifies the
signature. A newer message of the run brings a new pair that replaces the old one. A run with no pair sends neither
header, and the gateway refuses the call. The gateway's refusals map to a run state: `prompt_expired` parks the run
until the person's next message, `prompt_signature_invalid` and `prompt_signature_required` do not park it
([the gateway page](02-the-model-gateway.md), [the extension](../extensions.md)). The card lists
`prompt-statement/v1` with `MODEL_AUTH=injector` and with `MODEL_AUTH=leaf`. The leaf alone bills no one: the person's
envelope still says who pays.

**Retired settings.** These are exit 78 on every role, from the environment or from `adam.yaml`, with a line that
names the setting: every `TURN_*` variable (`TURN_SIGNING_KEY_FILE`, `TURN_SIGNING_KEY_ID`, `TURN_VERIFY_KEYS_FILE`),
every `RUN_CERT_*` variable (`RUN_CERT_ISSUER` and the rest), and their file keys `signing.turn.*` and `run_cert.*`.
The `coder-signed` image and the `run-signer` sidecar are gone. A deployment that sets one removes it and sets
`LEAF_SOURCE`. The card's key (`A2A_CARD_SIGNING_*`) is a different thing and stays.
