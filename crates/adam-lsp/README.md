# adam-lsp

The language-server client of the adam-rs coder
(ADR 0044, slice 17):
start a language server per run, slot, language and project root, keep it between calls, speak the protocol to it and map
what a model says (a line and a symbol) to what a server wants (a line and a column).

## Parts

- [Where it sits](docs/where-it-sits.md)
- [API](docs/api.md)
- [Features and variables, Safety, Tests](docs/features-and-variables.md)
