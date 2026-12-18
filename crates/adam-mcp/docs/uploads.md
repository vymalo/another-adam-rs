# adam-mcp: uploads (`uploads/v1`)

`FileUploads` decides where a file over the inline threshold goes. It has three required methods (`threshold()`, `available(&context)`, `send(..)`). `adam-ui` implements it. `send_by_reference(..)` turns bytes into the artifact that names them.

With `McpPolicy::file_uploads`, a file of a `files: true` result over `min(threshold, 4 MiB)` goes by reference when the run can upload. When it cannot, it is refused if the threshold is under 4 MiB, else the usual 4 MiB rule applies. **It never falls back to inline.** No uploaded byte reaches a result's text, a line, an artifact or a log. Refusals are sentences the model reads.
