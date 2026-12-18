# Overview

A Windows named pipe made with no security descriptor gets a default one that lets `Everyone` read it. A user who can read
the pipe can take a connection from the real client, and read what a command writes. This crate makes the pipe with a
descriptor of its own, and keeps the one place that needs `unsafe` out of
[`adam-git-sandbox`](../../adam-git-sandbox/README.md), which stays `forbid(unsafe_code)`.
