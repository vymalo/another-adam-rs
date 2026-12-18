# Over stdio

With `TestHttpServer::start_scripted(token, Script { instructions, prompts })` the server also says `instructions` when it initializes and serves prompts (`TestPrompt::new(name, description).argument(name, required).user(text).assistant(text).image()`; `{{name}}` in a text is filled with the argument of that name); `prompt_gets()` counts `prompts/get`. `Script` also has `hang_prompt_list` (`prompts/list` never answers) and `list_tools_delay_ms`; a `TestPrompt` can `hangs()` (`prompts/get` never answers) or `fails(message)` (an MCP error). **Breaking:** `Script` gained fields, so a literal needs `..Default::default()`.

## Over stdio
