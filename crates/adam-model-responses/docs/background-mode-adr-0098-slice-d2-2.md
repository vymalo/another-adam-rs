# Background mode (ADR 0098, slice D2) (2)

`ModelClient::serves` lists the stream only, as before D2, until `.with_background_window(..)` adds `Background` on the
Responses wire only (the chat client declares none), with the window (`2h` or `8h`; none for `soonest`) and
`Retention::Temporary`, so `adam_model::resolve` can choose it and `MODEL_URGENCY_RETENTION=forbid` skips it.
A request with `urgency: Deferred` is then served so; `Bulk` is refused with class `Unsupported`. A deployment turns it on with
`MODEL_BACKGROUND_WINDOW` (`off`, the default, `soonest`, `2h` or `8h`; `adam-service` calls `.with_background_window(..)` in
`ModelConfig::client`, only on `MODEL_WIRE=responses`), and nothing else does: without the setting no call is deferred.
