# API at a glance (5)

  header. It is the default credentials provider (`StaticBearer`), asked for each call like any other. The gateway's address is not shown either: the `Debug` of `OpenAiConfig` and of
  `OpenAiCompatible` print its scheme, host and port only (`endpoint_for_logs(url)`, public: `<unset>` for a blank
  one, `<set>` for one that is no absolute URL), because a deployment keeps the address in a secret
  (an internal host, a tenant in the path, a key in the query).
* A message whose content has several text parts (a continued conversation merges adjacent
  user messages) goes out as **one string**, the parts joined with a blank line (`\n\n`); the
  parts stay in the stored state. An array of typed parts is for a part that is not text
  (`ContentPart::Image`; a `ContentPart::File` is refused, see below), so a chat template that wants a string content always gets one.
* A request with a file named by id (`ContentPart::File`) is refused before any call, with `InvalidRequest` (class `Invalid`): this wire cannot send a file by id, and a file is never dropped (ADR 0112).
