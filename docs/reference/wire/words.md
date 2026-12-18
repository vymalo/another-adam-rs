# Words of the wire

| Word | Meaning |
|---|---|
| compact signed wire | media type `application/vnd.another.cose+cbor-seq; v=1`, from the public `adam-cose-stream` crate. A body of 4 KiB or less is one `COSE_Sign1`; a larger one is a signed head and signed, chained chunks |
| inner type | the type inside the signature; for procedures, CrateStack's CBOR, never JSON |
| answer form | an answer whose item 0 is unsigned and names the inner type, then the service's items |
| signed binding | the A2A methods as the procedures of `a2a.cstack` on `/rpc` (`A2A_BINDINGS` names `signed`) |
| standard bindings | JSON-RPC and HTTP+JSON (`A2A_BINDINGS` names `standard`) |
