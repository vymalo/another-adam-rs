# Embed adam in your own program

adam-rs is a library first (ADR 0001): a host binary composes crates, and `adam-agent` and `adam-coder` are two such
compositions. To serve an agent made of files, do not embed: [write an agent](write-an-agent.md). To run adam
inside an application with no server (a desktop or a phone), read [embed adam in an application](embed-in-an-app.md).

* [Pick a level](embed-adam/pick-a-level.md)
* [Steps](embed-adam/steps.md)
* [Pitfalls](embed-adam/pitfalls.md)

The API of every library crate: [Rust API](../rust/adam/index.html){target="_self"}.
