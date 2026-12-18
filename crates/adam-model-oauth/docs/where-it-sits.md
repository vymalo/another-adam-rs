# Where it sits

An **adapter** of the credentials port in [`adam-model`](../../adam-model/README.md)
(ADR 0058). A
client that takes a provider ([`adam-model-responses`](../../adam-model-responses/README.md)'s `with_credentials`) asks it
for the headers of every model call. [`adam-service`](../../adam-service/README.md) builds one from `MODEL_AUTH=device`
and `MODEL_OAUTH_*`; a host that embeds adam and already holds the person's session gives its own provider
instead. Nothing here knows a particular issuer: the issuer, the client id and the scope are settings.
